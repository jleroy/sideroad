//! The devices connected to this Mac, for the sidebar of the app and the
//! command line.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use futures::channel::mpsc;
use futures::{StreamExt, future};
use sideroad_device::{Device, Event, Udid, Usbmuxd, mac};

use crate::error::{Result, SideroadError};
use crate::runtime;

/// Connection identifier of this Mac, which usbmuxd never uses.
const THIS_MAC: u32 = u32::MAX;

/// What kind of device it is, to pick a matching icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum DeviceKind {
    Mac,
    IPhone,
    IPad,
    IPod,
    AppleTv,
    AppleWatch,
    VisionPro,
    Unknown,
}

impl DeviceKind {
    /// Kind of a device registered on the Apple Developer website, whose
    /// class is such as "iphone" or "ipad".
    pub(crate) fn from_registered_class(class: &str) -> Self {
        match class.to_ascii_lowercase().as_str() {
            "iphone" => Self::IPhone,
            "ipad" => Self::IPad,
            "ipod" => Self::IPod,
            "tvos" | "appletv" | "apple_tv" => Self::AppleTv,
            "watch" | "apple_watch" => Self::AppleWatch,
            "mac" => Self::Mac,
            "visionpro" | "realitydevice" | "apple_vision_pro" => {
                Self::VisionPro
            }
            _ => Self::Unknown,
        }
    }
}

impl From<sideroad_device::DeviceKind> for DeviceKind {
    fn from(kind: sideroad_device::DeviceKind) -> Self {
        use sideroad_device::DeviceKind as Kind;
        match kind {
            Kind::IPhone => Self::IPhone,
            Kind::IPad => Self::IPad,
            Kind::IPod => Self::IPod,
            Kind::AppleTv => Self::AppleTv,
            Kind::AppleWatch => Self::AppleWatch,
            Kind::VisionPro => Self::VisionPro,
            Kind::Unknown => Self::Unknown,
        }
    }
}

/// How the device is connected to this Mac.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ConnectionKind {
    /// This Mac itself.
    Local,
    Usb,
    Network,
}

/// One connection to a device: a device connected with a cable and over
/// Wi-Fi has two.
#[derive(Debug, Clone, uniffi::Record)]
pub struct DeviceInfo {
    /// Identifier of the connection, which changes each time the device
    /// connects.
    pub connection_id: u32,
    pub udid: String,
    pub name: String,
    pub kind: DeviceKind,
    pub connection: ConnectionKind,
    /// Model identifier, such as "iPhone13,1". Empty for this Mac.
    pub model_identifier: String,
    /// iOS version, such as "26.1". Empty for this Mac.
    pub os_version: String,
}

/// Receives the devices as they are connected and disconnected.
///
/// Methods are called from a background thread.
#[uniffi::export(with_foreign)]
pub trait DeviceObserver: Send + Sync {
    fn device_connected(&self, device: DeviceInfo);
    fn device_disconnected(&self, connection_id: u32);
}

/// Starts watching devices. Call it once: `observer` first receives this Mac
/// and the devices already connected, then every change.
///
/// `mac_name` is the computer name of this Mac, under which it is registered
/// with Apple.
#[uniffi::export]
pub fn start_device_monitor(
    observer: Arc<dyn DeviceObserver>,
    mac_name: String,
) {
    if let Some(mac) = this_mac(mac_name) {
        observer.device_connected(mac);
    }

    // Watching usbmuxd isn't `Send`: it runs on its own thread.
    std::thread::Builder::new()
        .name("sideroad-devices".into())
        .spawn(move || runtime::block_on_current_thread(watch(observer)))
        .expect("failed to start the device monitor");
}

/// This Mac and the devices connected to it, each through its fastest
/// connection, at this moment.
#[uniffi::export]
pub async fn connected_devices(mac_name: String) -> Result<Vec<DeviceInfo>> {
    runtime::spawn_blocking(move || async move {
        let mut connections = Usbmuxd::system()
            .connections()
            .await
            .map_err(SideroadError::failed)?;
        connections.sort_by_key(|device| device.connection);
        let mut devices: Vec<_> = this_mac(mac_name).into_iter().collect();
        let mut listed = HashSet::new();
        for device in connections {
            if listed.insert(device.udid.clone()) {
                devices.push(info(&device).await);
            }
        }
        Ok(devices)
    })
    .await
}

fn this_mac(name: String) -> Option<DeviceInfo> {
    let udid = mac::udid()?;
    Some(DeviceInfo {
        connection_id: THIS_MAC,
        udid: udid.0,
        name: if name.is_empty() { "Mac".into() } else { name },
        kind: DeviceKind::Mac,
        connection: ConnectionKind::Local,
        model_identifier: String::new(),
        os_version: String::new(),
    })
}

/// Reports the connections to `observer`, and starts again when usbmuxd
/// stops answering, such as when it restarts.
async fn watch(observer: Arc<dyn DeviceObserver>) {
    let usbmuxd = Usbmuxd::system();
    let mut reported = HashSet::new();
    loop {
        let (sender, mut receiver) = mpsc::unbounded();
        let watching = usbmuxd.watch(|event| {
            sender.unbounded_send(event).ok();
        });
        // Reading the details of a device takes a moment: the events wait
        // in the channel meanwhile.
        let reporting = async {
            while let Some(event) = receiver.next().await {
                report(event, observer.as_ref(), &mut reported).await;
            }
        };
        let watching = Box::pin(watching);
        let error = match future::select(watching, Box::pin(reporting)).await {
            future::Either::Left((error, _)) => error,
            future::Either::Right(((), _)) => continue,
        };
        log::warn!("Stopped watching devices: {error}");
        // The connections will be reported again.
        for connection_id in reported.drain() {
            observer.device_disconnected(connection_id);
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
}

async fn report(
    event: Event,
    observer: &dyn DeviceObserver,
    reported: &mut HashSet<u32>,
) {
    match event {
        Event::Connected(device) => {
            reported.insert(device.connection_id);
            observer.device_connected(info(&device).await);
        }
        Event::Disconnected(connection_id) => {
            reported.remove(&connection_id);
            observer.device_disconnected(connection_id);
        }
    }
}

/// How long a device has to give its details: the other devices wait
/// meanwhile, and one over Wi-Fi may not answer.
const INFO_TIMEOUT: Duration = Duration::from_secs(5);

async fn info(device: &Device) -> DeviceInfo {
    let info = match tokio::time::timeout(INFO_TIMEOUT, device.info()).await {
        Ok(Ok(info)) => Ok(info),
        Ok(Err(error)) => Err(error.to_string()),
        Err(_) => Err("no answer".to_owned()),
    };
    let info = info.unwrap_or_else(|error| {
        log::warn!("Cannot read the details of {}: {error}", device.udid);
        sideroad_device::DeviceInfo {
            name: String::new(),
            kind: sideroad_device::DeviceKind::Unknown,
            model_identifier: String::new(),
            os_version: None,
        }
    });
    DeviceInfo {
        connection_id: device.connection_id,
        udid: device.udid.0.clone(),
        name: info.name,
        kind: info.kind.into(),
        connection: match device.connection {
            sideroad_device::Connection::Usb => ConnectionKind::Usb,
            sideroad_device::Connection::Network => ConnectionKind::Network,
        },
        model_identifier: info.model_identifier,
        os_version: info
            .os_version
            .map(|version| version.to_string())
            .unwrap_or_default(),
    }
}

/// The connected device with this UDID, through its fastest connection.
pub(crate) async fn device(udid: &str) -> Result<Device> {
    Usbmuxd::system()
        .device(&Udid(udid.to_owned()))
        .await
        .map_err(|error| match error {
            sideroad_device::devices::Error::NotConnected => {
                SideroadError::DeviceNotFound
            }
            error => SideroadError::failed(error),
        })
}

/// Whether the UDID is the one of this Mac.
pub(crate) fn is_this_mac(udid: &str) -> bool {
    mac::udid().is_some_and(|mac| mac.0.eq_ignore_ascii_case(udid))
}

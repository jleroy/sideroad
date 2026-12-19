use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};

use futures::StreamExt;
use idevice::IdeviceService;
use idevice::lockdown::LockdownClient;
use idevice::usbmuxd::{
    Connection, UsbmuxdAddr, UsbmuxdConnection, UsbmuxdDevice, UsbmuxdListenEvent,
};
use sideroad_utils::Device;

use crate::error::{Result, SideroadError};
use crate::runtime;

/// Identifier of this Mac in the device list (usbmuxd never uses it).
pub const THIS_MAC_ID: u32 = u32::MAX;

/// Devices currently connected, by identifier.
static DEVICES: LazyLock<Mutex<HashMap<u32, Device>>> = LazyLock::new(Default::default);

/// iOS versions of the connected devices, by identifier.
static OS_VERSIONS: LazyLock<Mutex<HashMap<u32, String>>> = LazyLock::new(Default::default);

/// Returns the iOS version of the connected device as (major, minor), if
/// known.
pub(crate) fn os_version(id: u32) -> Option<(u32, u32)> {
    let versions = OS_VERSIONS.lock().unwrap();
    let mut parts = versions.get(&id)?.split('.').map(|p| p.parse::<u32>().ok());
    let major = parts.next()??;
    let minor = parts.next().flatten().unwrap_or(0);
    Some((major, minor))
}

/// Returns the connected device with this identifier.
pub(crate) fn device(id: u32) -> Result<Device> {
    DEVICES
        .lock()
        .unwrap()
        .get(&id)
        .cloned()
        .ok_or(SideroadError::DeviceNotFound)
}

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
    fn from_device_class(class: &str) -> Self {
        match class {
            "iPhone" => Self::IPhone,
            "iPad" => Self::IPad,
            "iPod" => Self::IPod,
            "AppleTV" => Self::AppleTv,
            "Watch" => Self::AppleWatch,
            "RealityDevice" => Self::VisionPro,
            _ => Self::Unknown,
        }
    }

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
            "visionpro" | "realitydevice" | "apple_vision_pro" => Self::VisionPro,
            _ => Self::Unknown,
        }
    }

    /// Guesses the kind from a product type such as "iPhone13,2", for devices
    /// that don't report their class.
    fn from_product_type(product_type: &str) -> Self {
        Self::from_device_class(
            product_type.trim_end_matches(|c: char| c.is_ascii_digit() || c == ','),
        )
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

#[derive(Debug, Clone, uniffi::Record)]
pub struct DeviceInfo {
    /// Identifier to pass to the other functions; changes on each connection.
    pub id: u32,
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
    fn device_disconnected(&self, id: u32);
}

/// Starts watching devices. Call it once: `observer` first receives this Mac
/// and the devices already connected, then every change.
///
/// `mac_name` is the computer name of this Mac, under which it is registered
/// with Apple.
#[uniffi::export]
pub fn start_device_monitor(observer: Arc<dyn DeviceObserver>, mac_name: String) {
    if let Some(udid) = sideroad_gestalt::get_udid() {
        let device = Device {
            name: if mac_name.is_empty() {
                "Mac".into()
            } else {
                mac_name
            },
            udid,
            device_id: THIS_MAC_ID,
            usbmuxd_device: None,
            is_mac: true,
        };
        observer.device_connected(DeviceInfo {
            id: THIS_MAC_ID,
            udid: device.udid.clone(),
            name: device.name.clone(),
            kind: DeviceKind::Mac,
            connection: ConnectionKind::Local,
            model_identifier: String::new(),
            os_version: String::new(),
        });
        DEVICES.lock().unwrap().insert(THIS_MAC_ID, device);
    }

    // The usbmuxd event stream is not `Send`: watch it on its own thread.
    std::thread::Builder::new()
        .name("sideroad-devices".into())
        .spawn(move || runtime::block_on_current_thread(watch_devices(observer)))
        .expect("failed to start the device monitor");
}

async fn watch_devices(observer: Arc<dyn DeviceObserver>) {
    let mut muxer = match UsbmuxdConnection::default().await {
        Ok(muxer) => muxer,
        Err(e) => {
            log::error!("Cannot reach usbmuxd: {e}");
            return;
        }
    };

    for usbmuxd_device in muxer.get_devices().await.unwrap_or_default() {
        add_device(usbmuxd_device, observer.as_ref()).await;
    }

    let mut events = match muxer.listen().await {
        Ok(events) => events,
        Err(e) => {
            log::error!("Cannot listen to usbmuxd events: {e}");
            return;
        }
    };

    while let Some(event) = events.next().await {
        match event {
            Ok(UsbmuxdListenEvent::Connected(usbmuxd_device)) => {
                add_device(usbmuxd_device, observer.as_ref()).await;
            }
            Ok(UsbmuxdListenEvent::Disconnected(id)) => {
                DEVICES.lock().unwrap().remove(&id);
                OS_VERSIONS.lock().unwrap().remove(&id);
                observer.device_disconnected(id);
            }
            Err(e) => log::warn!("usbmuxd event error: {e}"),
        }
    }
}

async fn add_device(usbmuxd_device: UsbmuxdDevice, observer: &dyn DeviceObserver) {
    let connection = match usbmuxd_device.connection_type {
        Connection::Usb => ConnectionKind::Usb,
        _ => ConnectionKind::Network,
    };

    let (name, kind, model_identifier, os_version) = match device_values(&usbmuxd_device).await {
        Ok(values) => values,
        Err(e) => {
            log::warn!("Cannot read the details of {}: {e}", usbmuxd_device.udid);
            (
                String::new(),
                DeviceKind::Unknown,
                String::new(),
                String::new(),
            )
        }
    };

    let device = Device {
        name: name.clone(),
        udid: usbmuxd_device.udid.clone(),
        device_id: usbmuxd_device.device_id,
        usbmuxd_device: Some(usbmuxd_device),
        is_mac: false,
    };
    let info = DeviceInfo {
        id: device.device_id,
        udid: device.udid.clone(),
        name,
        kind,
        connection,
        model_identifier,
        os_version,
    };

    OS_VERSIONS
        .lock()
        .unwrap()
        .insert(device.device_id, info.os_version.clone());
    DEVICES.lock().unwrap().insert(device.device_id, device);
    observer.device_connected(info);
}

/// Reads the name, kind, model identifier and iOS version of a device.
async fn device_values(
    usbmuxd_device: &UsbmuxdDevice,
) -> Result<(String, DeviceKind, String, String), idevice::IdeviceError> {
    let provider = usbmuxd_device.to_provider(UsbmuxdAddr::default(), "sideroad_info");
    let mut lockdown = LockdownClient::connect(&provider).await?;
    let values = lockdown.get_value(None, None).await?;

    let string = |key: &str| {
        values
            .as_dictionary()
            .and_then(|d| d.get(key))
            .and_then(|v| v.as_string())
            .unwrap_or_default()
            .to_string()
    };

    let product_type = string("ProductType");
    let kind = match DeviceKind::from_device_class(&string("DeviceClass")) {
        DeviceKind::Unknown => DeviceKind::from_product_type(&product_type),
        kind => kind,
    };

    Ok((
        string("DeviceName"),
        kind,
        product_type,
        string("ProductVersion"),
    ))
}

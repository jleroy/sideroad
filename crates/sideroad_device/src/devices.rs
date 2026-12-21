//! Devices connected over USB or the network, through usbmuxd.

use std::fmt;

use futures::StreamExt;
use idevice::lockdown::LockdownClient;
use idevice::provider::UsbmuxdProvider;
use idevice::usbmuxd::{
    self, UsbmuxdAddr, UsbmuxdConnection, UsbmuxdDevice, UsbmuxdListenEvent,
};
use idevice::{IdeviceError, IdeviceService};
use plist::Value;

use crate::LABEL;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Cannot reach usbmuxd")]
    Usbmuxd(#[source] IdeviceError),
    #[error("Cannot read the details of the device")]
    Lockdown(#[source] IdeviceError),
    #[error("The device is not connected")]
    NotConnected,
}

/// Unique identifier of a device, such as `00008103-001A515226DB001E`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Udid(pub String);

impl fmt::Display for Udid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// The usbmuxd daemon of macOS, which connects to the devices.
#[derive(Debug, Clone)]
pub struct Usbmuxd(pub UsbmuxdAddr);

impl Usbmuxd {
    /// The daemon of this Mac, or the one in `USBMUXD_SOCKET_ADDRESS`.
    pub fn system() -> Self {
        Self(UsbmuxdAddr::from_env_var().unwrap_or_default())
    }

    pub(crate) async fn connect(&self) -> Result<UsbmuxdConnection, Error> {
        self.0.connect(0).await.map_err(Error::Usbmuxd)
    }

    /// The connections to the devices: a device connected with a cable and
    /// over Wi-Fi appears twice.
    pub async fn connections(&self) -> Result<Vec<Device>, Error> {
        let devices = self
            .connect()
            .await?
            .get_devices()
            .await
            .map_err(Error::Usbmuxd)?;
        Ok(devices.into_iter().map(|d| self.device_for(d)).collect())
    }

    /// The device with this UDID, through its fastest connection: with a
    /// cable if it has one.
    pub async fn device(&self, udid: &Udid) -> Result<Device, Error> {
        self.connections()
            .await?
            .into_iter()
            .filter(|device| device.udid == *udid)
            .min_by_key(|device| device.connection)
            .ok_or(Error::NotConnected)
    }

    /// Calls `on_event` with the connections already there, then with each
    /// change. Returns why it stopped, such as usbmuxd closing the
    /// connection.
    ///
    /// The future isn't `Send`: run it on a thread of its own.
    pub async fn watch(&self, mut on_event: impl FnMut(Event)) -> Error {
        let mut connection = match self.connect().await {
            Ok(connection) => connection,
            Err(error) => return error,
        };
        // On the same connection: `ListDevices` gives usbmuxd the version of
        // the client, and it only reports the devices connected over Wi-Fi
        // to clients that gave it.
        match connection.get_devices().await {
            Ok(devices) => {
                for device in devices {
                    on_event(Event::Connected(self.device_for(device)));
                }
            }
            Err(error) => return Error::Usbmuxd(error),
        }
        let mut events = match connection.listen().await {
            Ok(events) => events,
            Err(error) => return Error::Usbmuxd(error),
        };
        while let Some(event) = events.next().await {
            on_event(match event {
                Ok(UsbmuxdListenEvent::Connected(device)) => {
                    Event::Connected(self.device_for(device))
                }
                Ok(UsbmuxdListenEvent::Disconnected(id)) => {
                    Event::Disconnected(id)
                }
                Err(error) => return Error::Usbmuxd(error),
            });
        }
        Error::NotConnected
    }

    fn device_for(&self, device: UsbmuxdDevice) -> Device {
        Device {
            udid: Udid(device.udid.clone()),
            connection_id: device.device_id,
            connection: match device.connection_type {
                usbmuxd::Connection::Usb => Connection::Usb,
                _ => Connection::Network,
            },
            usbmuxd: self.clone(),
            device,
        }
    }
}

/// A change in the connections to the devices.
#[derive(Debug, Clone)]
pub enum Event {
    Connected(Device),
    /// The connection with this identifier is gone.
    Disconnected(u32),
}

/// How a device is connected to this Mac, the fastest first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Connection {
    Usb,
    Network,
}

/// One connection to a device.
#[derive(Debug, Clone)]
pub struct Device {
    pub udid: Udid,
    /// Identifier of the connection in usbmuxd, which changes each time the
    /// device connects.
    pub connection_id: u32,
    pub connection: Connection,
    usbmuxd: Usbmuxd,
    device: UsbmuxdDevice,
}

impl Device {
    pub(crate) fn provider(&self) -> UsbmuxdProvider {
        self.device.to_provider(self.usbmuxd.0.clone(), LABEL)
    }

    pub(crate) fn usbmuxd(&self) -> &Usbmuxd {
        &self.usbmuxd
    }

    /// Reads the name, kind, model and iOS version of the device.
    pub async fn info(&self) -> Result<DeviceInfo, Error> {
        let mut lockdown = LockdownClient::connect(&self.provider())
            .await
            .map_err(Error::Lockdown)?;
        let values = lockdown
            .get_value(None, None)
            .await
            .map_err(Error::Lockdown)?;
        Ok(DeviceInfo::from_values(&values))
    }
}

/// What a device says about itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceInfo {
    pub name: String,
    pub kind: DeviceKind,
    /// Model identifier, such as "iPhone13,1".
    pub model_identifier: String,
    pub os_version: Option<OsVersion>,
}

impl DeviceInfo {
    fn from_values(values: &Value) -> Self {
        let string = |key: &str| {
            values
                .as_dictionary()
                .and_then(|values| values.get(key))
                .and_then(Value::as_string)
                .unwrap_or_default()
                .to_owned()
        };
        let model_identifier = string("ProductType");
        let kind = match DeviceKind::from_class(&string("DeviceClass")) {
            DeviceKind::Unknown => DeviceKind::from_model(&model_identifier),
            kind => kind,
        };
        Self {
            name: string("DeviceName"),
            kind,
            model_identifier,
            os_version: OsVersion::parse(&string("ProductVersion")),
        }
    }
}

/// What kind of device it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceKind {
    IPhone,
    IPad,
    IPod,
    AppleTv,
    AppleWatch,
    VisionPro,
    Unknown,
}

impl DeviceKind {
    /// Kind from the class the device reports, such as "iPhone".
    fn from_class(class: &str) -> Self {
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

    /// Kind from a model identifier such as "iPhone13,2", for devices that
    /// don't report their class.
    fn from_model(model: &str) -> Self {
        Self::from_class(
            model.trim_end_matches(|c: char| c.is_ascii_digit() || c == ','),
        )
    }
}

/// Version of iOS, such as 17.4.1.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct OsVersion {
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
}

impl OsVersion {
    pub const fn new(major: u32, minor: u32) -> Self {
        Self {
            major,
            minor,
            patch: 0,
        }
    }

    /// Reads a version such as "17.4" or "17.4.1".
    pub fn parse(version: &str) -> Option<Self> {
        let mut parts = version.split('.').map(str::parse::<u32>);
        let major = parts.next()?.ok()?;
        let minor = parts.next().unwrap_or(Ok(0)).ok()?;
        let patch = parts.next().unwrap_or(Ok(0)).ok()?;
        Some(Self {
            major,
            minor,
            patch,
        })
    }
}

impl fmt::Display for OsVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}", self.major, self.minor)?;
        if self.patch != 0 {
            write!(f, ".{}", self.patch)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{FakeDevice, FakeUsbmuxd};

    #[tokio::test]
    async fn lists_the_connections() {
        let usbmuxd = FakeUsbmuxd::start(vec![
            FakeDevice::usb(1, "A"),
            FakeDevice::network(2, "A"),
            FakeDevice::network(3, "B"),
        ]);
        let connections = usbmuxd.usbmuxd.connections().await.unwrap();
        let summary: Vec<_> = connections
            .iter()
            .map(|d| (d.connection_id, d.udid.0.as_str(), d.connection))
            .collect();
        assert_eq!(
            summary,
            [
                (1, "A", Connection::Usb),
                (2, "A", Connection::Network),
                (3, "B", Connection::Network),
            ]
        );
    }

    #[tokio::test]
    async fn prefers_the_cable() {
        let usbmuxd = FakeUsbmuxd::start(vec![
            FakeDevice::network(2, "A"),
            FakeDevice::usb(1, "A"),
        ]);
        let device = usbmuxd.usbmuxd.device(&Udid("A".into())).await.unwrap();
        assert_eq!(device.connection_id, 1);
        assert!(matches!(
            usbmuxd.usbmuxd.device(&Udid("B".into())).await,
            Err(Error::NotConnected)
        ));
    }

    #[tokio::test]
    async fn reports_an_unreachable_usbmuxd() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("missing").to_string_lossy().into_owned();
        let usbmuxd = Usbmuxd(UsbmuxdAddr::UnixSocket(path));
        assert!(matches!(
            usbmuxd.connections().await,
            Err(Error::Usbmuxd(_))
        ));
        let mut events = 0;
        let error = usbmuxd.watch(|_| events += 1).await;
        assert!(matches!(error, Error::Usbmuxd(_)));
        assert_eq!(events, 0);
    }

    #[tokio::test]
    async fn watches_the_connections() {
        let usbmuxd = FakeUsbmuxd::start(vec![FakeDevice::usb(1, "A")]);
        usbmuxd.attach_later(FakeDevice::network(2, "B"));
        usbmuxd.detach_later(1);
        let mut events = Vec::new();
        let error = usbmuxd
            .usbmuxd
            .watch(|event| {
                events.push(match event {
                    Event::Connected(device) => {
                        format!("+{} {}", device.connection_id, device.udid)
                    }
                    Event::Disconnected(id) => format!("-{id}"),
                })
            })
            .await;
        // The fake daemon closes the connection after the events.
        assert!(matches!(error, Error::Usbmuxd(_)));
        assert_eq!(events, ["+1 A", "+2 B", "-1"]);
    }

    #[tokio::test]
    async fn reads_the_details_of_the_device() {
        let usbmuxd = FakeUsbmuxd::start(vec![
            FakeDevice::usb(1, "A").with_values(&[
                ("DeviceName", "iPad de Test"),
                ("DeviceClass", "iPad"),
                ("ProductType", "iPad13,1"),
                ("ProductVersion", "26.1"),
            ]),
            FakeDevice::usb(2, "B")
                .with_values(&[("ProductType", "iPhone13,2")]),
            FakeDevice::usb(3, "C").refusing_connections(),
        ]);
        let device = |udid: &str| {
            let usbmuxd = usbmuxd.usbmuxd.clone();
            let udid = Udid(udid.into());
            async move { usbmuxd.device(&udid).await.unwrap().info().await }
        };
        assert_eq!(
            device("A").await.unwrap(),
            DeviceInfo {
                name: "iPad de Test".into(),
                kind: DeviceKind::IPad,
                model_identifier: "iPad13,1".into(),
                os_version: Some(OsVersion::new(26, 1)),
            }
        );
        let b = device("B").await.unwrap();
        assert_eq!((b.kind, b.os_version), (DeviceKind::IPhone, None));
        assert!(matches!(device("C").await, Err(Error::Lockdown(_))));
    }

    #[test]
    fn reads_the_kinds() {
        for (class, kind) in [
            ("iPod", DeviceKind::IPod),
            ("AppleTV", DeviceKind::AppleTv),
            ("Watch", DeviceKind::AppleWatch),
            ("RealityDevice", DeviceKind::VisionPro),
            ("Toaster", DeviceKind::Unknown),
        ] {
            assert_eq!(DeviceKind::from_class(class), kind);
        }
        assert_eq!(DeviceKind::from_model("iPod9,1"), DeviceKind::IPod);
    }

    #[test]
    fn reads_and_writes_versions() {
        let version = OsVersion::parse("17.4.1").unwrap();
        assert_eq!(version.to_string(), "17.4.1");
        assert_eq!(OsVersion::parse("18").unwrap().to_string(), "18.0");
        assert!(version > OsVersion::new(17, 4));
        assert!(version < OsVersion::new(17, 5));
        assert_eq!(OsVersion::parse(""), None);
        assert_eq!(OsVersion::parse("17.x"), None);
        assert_eq!(OsVersion::parse("17.4.x"), None);
    }
}

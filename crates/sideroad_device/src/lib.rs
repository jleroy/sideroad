//! The devices connected to this Mac and this Mac itself: finding them,
//! installing apps on them, and pairing with them.

pub mod devices;
pub mod install;
pub mod mac;
pub mod pairing;

#[cfg(test)]
mod testing;

pub use devices::{
    Connection, Device, DeviceInfo, DeviceKind, Event, OsVersion, Udid, Usbmuxd,
};
pub use pairing::PairingApp;

/// Label of the connections to the services of the devices, in their logs.
const LABEL: &str = "sideroad";

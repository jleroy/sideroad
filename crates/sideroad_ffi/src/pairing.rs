use sideroad_store::get_data_path;
use sideroad_utils::SignerApp;

use crate::devices;
use crate::error::{Result, SideroadError};
use crate::runtime;

/// Apps whose pairing file Sideroad no longer installs.
// TODO: remove once these apps are removed from `SignerApp`.
const UNSUPPORTED_APPS: &[SignerApp] = &[
    SignerApp::Antrag,
    SignerApp::Protokolle,
    SignerApp::SparseBox,
    SignerApp::EnsWilde,
    SignerApp::Reynard,
];

/// An installed app that needs a pairing file.
#[derive(Debug, Clone, uniffi::Record)]
pub struct PairingApp {
    pub name: String,
    pub bundle_identifier: String,
}

/// Lists the apps installed on the device that need a pairing file.
#[uniffi::export]
pub async fn pairing_apps(device_id: u32) -> Result<Vec<PairingApp>> {
    let device = devices::device(device_id)?;
    runtime::spawn(async move {
        let apps = device.installed_apps().await?;
        Ok(apps
            .into_iter()
            .filter(|a| !UNSUPPORTED_APPS.contains(&a.app))
            .filter_map(|a| {
                Some(PairingApp {
                    name: a.app.to_string(),
                    bundle_identifier: a.bundle_id?,
                })
            })
            .collect())
    })
    .await
}

/// Installs a pairing file for this device in the app.
///
/// With `remote_pairing` (iOS 17.4 and later), the file is a remote pairing
/// record, used over the network without usbmuxd.
#[uniffi::export]
pub async fn install_pairing_file(
    device_id: u32,
    bundle_identifier: String,
    remote_pairing: bool,
) -> Result<()> {
    let device = devices::device(device_id)?;
    runtime::spawn(async move {
        let app = SignerApp::from_bundle_identifier(Some(&bundle_identifier));
        let path = app
            .pairing_file_path()
            .ok_or_else(|| SideroadError::failed("This app does not use a pairing file."))?;

        if remote_pairing {
            device
                .install_remote_pairing_record(&bundle_identifier, path, get_data_path())
                .await?;
        } else {
            device
                .install_pairing_record(&bundle_identifier, path)
                .await?;
        }
        Ok(())
    })
    .await
}

/// Pairs the device with this Mac again; the user must tap Trust on it.
#[uniffi::export]
pub async fn trust_device(device_id: u32) -> Result<()> {
    let device = devices::device(device_id)?;
    runtime::spawn(async move { Ok(device.pair().await?) }).await
}

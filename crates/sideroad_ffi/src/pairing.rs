use sideroad_store::get_data_path;
use sideroad_utils::{Device, SignerApp};

use crate::devices;
use crate::error::{Result, SideroadError};
use crate::runtime;

/// First iOS version with remote pairing, the only pairing file format
/// Sideroad installs.
const MINIMUM_OS_VERSION: (u32, u32) = (17, 4);

/// Apps Sideroad installs a pairing file in, in the order they are listed.
const SUPPORTED_APPS: [SignerApp; 6] = [
    SignerApp::ByeTunes,
    SignerApp::Feather,
    SignerApp::Ksign,
    SignerApp::LiveContainer,
    SignerApp::SideStore,
    SignerApp::StikDebug,
];

/// First iOS version on which Sideroad installs a pairing file in the app.
fn minimum_os_version(app: SignerApp) -> (u32, u32) {
    match app {
        // Reads a lockdown pairing file before iOS 26.4.
        SignerApp::ByeTunes => (26, 4),
        _ => MINIMUM_OS_VERSION,
    }
}

/// Where the app reads its remote pairing file on this iOS version, or
/// `None` if Sideroad doesn't install one in this app.
fn pairing_file_path(app: SignerApp, os_version: (u32, u32)) -> Option<&'static str> {
    use SignerApp::*;
    if os_version < minimum_os_version(app) {
        return None;
    }
    match app {
        // SideStore 0.7 and later, also when embedded in LiveContainer.
        SideStore => Some("/Documents/ALTPairingFile.mobiledevicepairing"),
        LiveContainer | LiveContainerAndSideStore => {
            Some("/Documents/SideStore/Documents/ALTPairingFile.mobiledevicepairing")
        }
        Feather | Ksign | StikDebug => Some("/Documents/pairingFile.plist"),
        ByeTunes => Some("/Documents/pairing file/rpPairingFile.plist"),
        _ => None,
    }
}

/// Installs the remote pairing file of the device in the app.
async fn install(device: &Device, bundle_identifier: &str, path: &str) -> Result<()> {
    Ok(device
        .install_remote_pairing_record(&bundle_identifier.to_owned(), path, get_data_path())
        .await?)
}

fn supported_os_version(device_id: u32) -> Result<(u32, u32)> {
    devices::os_version(device_id)
        .filter(|v| *v >= MINIMUM_OS_VERSION)
        .ok_or_else(|| SideroadError::failed("Pairing files need iOS 17.4 or later."))
}

/// An app that takes a pairing file: one per copy installed on the device,
/// or one with no bundle identifier if it isn't installed.
#[derive(Debug, Clone, uniffi::Record)]
pub struct PairingApp {
    pub name: String,
    /// Bundle identifier of the installed copy.
    pub bundle_identifier: Option<String>,
    /// PNG icon of the installed copy.
    pub icon_png: Option<Vec<u8>>,
    /// iOS version the app needs to take a pairing file, such as "26.4",
    /// when the device runs an older one.
    pub required_os_version: Option<String>,
}

/// Lists the apps that take a pairing file, installed on the device or not.
///
/// Fails before iOS 17.4.
#[uniffi::export]
pub async fn pairing_apps(device_id: u32) -> Result<Vec<PairingApp>> {
    let os_version = supported_os_version(device_id)?;
    let device = devices::device(device_id)?;
    runtime::spawn(async move {
        let installed = device.installed_apps().await?;
        let mut apps = Vec::new();
        for app in SUPPORTED_APPS {
            let minimum = minimum_os_version(app);
            let required_os_version =
                (os_version < minimum).then(|| format!("{}.{}", minimum.0, minimum.1));
            let mut bundle_identifiers: Vec<_> = installed
                .iter()
                .filter(|a| a.app == app)
                .filter_map(|a| a.bundle_id.clone())
                .map(Some)
                .collect();
            if bundle_identifiers.is_empty() {
                bundle_identifiers.push(None);
            }
            bundle_identifiers.sort();
            apps.extend(
                bundle_identifiers
                    .into_iter()
                    .map(|bundle_identifier| PairingApp {
                        name: app.to_string(),
                        bundle_identifier,
                        icon_png: None,
                        required_os_version: required_os_version.clone(),
                    }),
            );
        }

        let bundle_identifiers: Vec<_> = apps
            .iter()
            .filter_map(|a| a.bundle_identifier.clone())
            .collect();
        match device.app_icons(&bundle_identifiers).await {
            Ok(icons) => {
                let mut icons = icons.into_iter();
                for app in apps.iter_mut().filter(|a| a.bundle_identifier.is_some()) {
                    app.icon_png = icons.next().flatten();
                }
            }
            Err(e) => log::warn!("Cannot read the app icons: {e}"),
        }
        Ok(apps)
    })
    .await
}

/// Installs the remote pairing file of the device in the app.
#[uniffi::export]
pub async fn install_pairing_file(device_id: u32, bundle_identifier: String) -> Result<()> {
    let os_version = supported_os_version(device_id)?;
    let device = devices::device(device_id)?;
    runtime::spawn(async move {
        let path = device
            .installed_apps()
            .await?
            .into_iter()
            .find(|a| a.bundle_id.as_deref() == Some(bundle_identifier.as_str()))
            .filter(|a| SUPPORTED_APPS.contains(&a.app))
            .and_then(|a| pairing_file_path(a.app, os_version))
            .ok_or_else(|| SideroadError::failed("This app does not take a pairing file."))?;
        install(&device, &bundle_identifier, path).await
    })
    .await
}

/// Pairs the device with this Mac again; the user must tap Trust on it.
#[uniffi::export]
pub async fn trust_device(device_id: u32) -> Result<()> {
    let device = devices::device(device_id)?;
    runtime::spawn(async move { Ok(device.pair().await?) }).await
}

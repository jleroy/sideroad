//! Pairing: trusting this Mac, and the pairing files of apps such as
//! SideStore.

use std::sync::Arc;

use sideroad_device::pairing::{self, InstalledApp};
use sideroad_device::{Device, OsVersion, PairingApp as App};

use crate::devices;
use crate::error::{Result, SideroadError};
use crate::runtime;

/// Keeps the remote pairing records of this Mac with the devices, which the
/// apps take as their pairing file.
#[uniffi::export(with_foreign)]
pub trait PairingRecordStore: Send + Sync {
    fn pairing_record(&self, udid: String) -> Option<Vec<u8>>;
    fn save_pairing_record(&self, udid: String, record: Vec<u8>);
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

/// iOS version of the device, if it can take pairing files: remote pairing
/// needs iOS 17.4 or later.
async fn supported_os_version(device: &Device) -> Result<OsVersion> {
    let minimum = App::ALL.map(App::minimum_os_version).into_iter().min();
    device
        .info()
        .await
        .map_err(SideroadError::failed)?
        .os_version
        .filter(|version| minimum.is_some_and(|minimum| *version >= minimum))
        .ok_or(SideroadError::PairingUnsupported)
}

/// Lists the apps that take a pairing file, installed on the device or not.
///
/// Fails before iOS 17.4.
#[uniffi::export]
pub async fn pairing_apps(udid: String) -> Result<Vec<PairingApp>> {
    runtime::spawn(async move {
        let device = devices::device(&udid).await?;
        let os_version = supported_os_version(&device).await?;
        let installed = pairing::installed_apps(&device).await?;
        Ok(list(&installed, os_version))
    })
    .await
}

fn list(installed: &[InstalledApp], os_version: OsVersion) -> Vec<PairingApp> {
    let mut apps = Vec::new();
    for app in App::ALL {
        let minimum = app.minimum_os_version();
        let required_os_version =
            (os_version < minimum).then(|| minimum.to_string());
        let copies = installed.iter().filter(|copy| copy.app == app);
        let before = apps.len();
        apps.extend(copies.map(|copy| PairingApp {
            name: app.name().to_owned(),
            bundle_identifier: Some(copy.bundle_identifier.clone()),
            icon_png: copy.icon_png.clone(),
            required_os_version: required_os_version.clone(),
        }));
        if apps.len() == before {
            apps.push(PairingApp {
                name: app.name().to_owned(),
                bundle_identifier: None,
                icon_png: None,
                required_os_version,
            });
        }
    }
    apps
}

/// Installs the remote pairing record of this Mac with the device in the
/// app, after checking that the device still accepts the stored one: else
/// a new one replaces it.
///
/// `host_name` is the computer name of this Mac, which the device shows for
/// a new pairing.
#[uniffi::export]
pub async fn install_pairing_file(
    udid: String,
    bundle_identifier: String,
    host_name: String,
    store: Arc<dyn PairingRecordStore>,
) -> Result<()> {
    // The store reads the Keychain, which blocks.
    runtime::spawn_blocking(move || async move {
        let device = devices::device(&udid).await?;
        let os_version = supported_os_version(&device).await?;
        let path = pairing::installed_apps(&device)
            .await?
            .into_iter()
            .find(|copy| copy.bundle_identifier == bundle_identifier)
            .and_then(|copy| copy.app.pairing_file_path(os_version))
            .ok_or(SideroadError::PairingFileNotTaken)?;

        let stored = store.pairing_record(udid.clone());
        let record = pairing::remote_pairing_record(
            &device,
            stored.as_deref(),
            &host_name,
        )
        .await?;
        if stored.as_ref() != Some(&record) {
            store.save_pairing_record(udid, record.clone());
        }
        pairing::send_pairing_file(&device, &bundle_identifier, path, &record)
            .await?;
        Ok(())
    })
    .await
}

/// Pairs the device with this Mac again; the user must tap Trust on it.
#[uniffi::export]
pub async fn trust_device(udid: String) -> Result<()> {
    runtime::spawn(async move {
        let device = devices::device(&udid).await?;
        Ok(pairing::trust(&device).await?)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_installed_and_missing_apps() {
        let installed = [
            InstalledApp {
                app: App::SideStore,
                bundle_identifier: "com.SideStore.SideStore.A".into(),
                icon_png: Some(vec![1]),
            },
            InstalledApp {
                app: App::SideStore,
                bundle_identifier: "com.SideStore.SideStore.B".into(),
                icon_png: None,
            },
        ];
        let apps = list(&installed, OsVersion::new(26, 0));
        let summary: Vec<_> = apps
            .iter()
            .map(|app| {
                (
                    app.name.as_str(),
                    app.bundle_identifier.as_deref(),
                    app.required_os_version.as_deref(),
                )
            })
            .collect();
        assert_eq!(
            summary,
            [
                ("ByeTunes", None, Some("26.4")),
                ("Feather", None, None),
                ("Ksign", None, None),
                ("LiveContainer", None, None),
                ("SideStore", Some("com.SideStore.SideStore.A"), None),
                ("SideStore", Some("com.SideStore.SideStore.B"), None),
                ("StikDebug", None, None),
            ]
        );
        assert_eq!(apps[4].icon_png, Some(vec![1]));
    }
}

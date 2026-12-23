//! Provisioning profiles imported with the private key of their certificate,
//! to sign without an Apple Account. The app keeps them: the profile in its
//! data, the key in the Keychain.

use std::sync::Arc;
use std::time::SystemTime;

use sideroad_signing::{Profile, entitlements, imported};

use crate::error::Result;
use crate::package::AppPackage;
use crate::runtime;

/// What the app shows of an imported profile.
#[derive(Debug, Clone, uniffi::Record)]
pub struct ProfileInfo {
    pub uuid: String,
    pub name: String,
    pub team_id: String,
    pub team_name: String,
    /// The bundle identifier of its App ID, `*` for any app.
    pub app_identifier: String,
    pub expiration: Option<SystemTime>,
    /// UDIDs of the devices it allows, unless it allows them all.
    pub devices: Vec<String>,
    pub all_devices: bool,
}

impl From<&Profile> for ProfileInfo {
    fn from(profile: &Profile) -> Self {
        Self {
            uuid: profile.uuid.clone(),
            name: profile.name.clone(),
            team_id: profile.team.clone(),
            team_name: profile.team_name.clone(),
            app_identifier: profile.identifier().unwrap_or_default().to_owned(),
            expiration: profile.expiration,
            devices: profile.devices.clone(),
            all_devices: profile.all_devices,
        }
    }
}

/// A profile just imported, with the private key of its certificate
/// (PKCS#8 PEM), to keep in the Keychain. Holds a secret: not `Debug`.
#[derive(uniffi::Record)]
pub struct ImportedProfile {
    pub info: ProfileInfo,
    pub private_key: String,
}

/// The profile and private key that sign an app. Holds a secret: not
/// `Debug`.
#[derive(uniffi::Record)]
pub struct SigningProfile {
    /// The `.mobileprovision` file.
    pub profile: Vec<u8>,
    pub private_key: String,
}

/// What signing an app with a profile changes in its entitlements and those
/// of its extensions.
#[derive(Debug, Clone, uniffi::Record)]
pub struct ProfileChanges {
    /// Entitlements that the profile doesn't allow, removed.
    pub removed_entitlements: Vec<String>,
    /// Whether app groups are replaced by those of the profile, which the
    /// other apps signed with it share.
    pub replaces_app_groups: bool,
    /// App groups removed: the profile has fewer.
    pub removed_app_groups: Vec<String>,
}

/// Imports the `profile` file with the private key of the `pkcs12` file,
/// opened without a password first, then with `password`.
///
/// Fails with [`SideroadError::CertificatePasswordRequired`] if it needs a
/// password and `password` is empty, and refuses a profile that doesn't
/// have the certificate of the key, or that has expired.
///
/// [`SideroadError::CertificatePasswordRequired`]:
/// crate::SideroadError::CertificatePasswordRequired
#[uniffi::export]
pub async fn import_profile(
    profile: Vec<u8>,
    pkcs12: Vec<u8>,
    password: String,
) -> Result<ImportedProfile> {
    runtime::spawn(async move {
        let imported =
            imported::import(profile, &pkcs12, &password, SystemTime::now())?;
        Ok(ImportedProfile {
            info: ProfileInfo::from(&imported.profile),
            private_key: imported.key,
        })
    })
    .await
}

/// The information of a saved `profile` file.
#[uniffi::export]
pub fn profile_info(profile: Vec<u8>) -> Result<ProfileInfo> {
    Ok(ProfileInfo::from(&Profile::parse(profile)?))
}

#[uniffi::export]
impl AppPackage {
    /// What signing the app with `profile` changes in its entitlements,
    /// read from the package.
    pub async fn profile_changes(
        self: Arc<Self>,
        profile: Vec<u8>,
    ) -> Result<ProfileChanges> {
        runtime::spawn(async move {
            let profile = Profile::parse(profile)?;
            let executables = self.package.entitlements()?;
            let changes = entitlements::profile_changes(
                &profile.entitlements,
                &profile.team,
                &executables,
            );
            Ok(ProfileChanges {
                removed_entitlements: changes.removed,
                replaces_app_groups: changes.app_groups.replaces_any(),
                removed_app_groups: changes.app_groups.removed,
            })
        })
        .await
    }
}

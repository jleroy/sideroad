use std::path::{Path, PathBuf};
use std::sync::Arc;

use sideroad_signing::bundle::Changes;
use sideroad_signing::{KnownApp, Package};

use crate::error::Result;
use crate::runtime;

/// An `.ipa` or `.tipa` file opened for signing.
///
/// The file is copied to a temporary directory, removed when the object is
/// released, so that the original can be moved meanwhile.
#[derive(uniffi::Object)]
pub struct AppPackage {
    pub(crate) package: Package,
    pub(crate) directory: tempfile::TempDir,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct PackageInfo {
    pub name: String,
    pub bundle_identifier: String,
    pub version: String,
    /// App icon as PNG data, if the package has one.
    pub icon_png: Option<Vec<u8>>,
    /// Number of app extensions and embedded apps, which each need an App ID
    /// when they are registered.
    pub extension_count: u32,
}

#[uniffi::export]
impl AppPackage {
    pub fn info(&self) -> PackageInfo {
        let info = &self.package.info;
        PackageInfo {
            name: info.name.clone(),
            bundle_identifier: info.identifier.clone(),
            version: info.version.clone(),
            icon_png: info.icon.clone(),
            extension_count: info
                .extension_count
                .try_into()
                .unwrap_or(u32::MAX),
        }
    }

    /// The Mac app that installing this app on this Mac would replace, such
    /// as `/Applications/MyApp.app`: installing fails while it is there.
    pub fn mac_app_in_the_way(&self) -> Option<String> {
        let applications =
            std::path::Path::new(sideroad_device::mac::APPLICATIONS);
        sideroad_device::mac::mac_app_in_the_way(
            &self.package.info.file_name,
            applications,
        )
        .map(|path| path.to_string_lossy().into_owned())
    }

    /// Recommended options for this app.
    pub fn default_options(&self) -> SigningOptions {
        SigningOptions {
            name: None,
            bundle_identifier: None,
            version: None,
            icon_path: None,
            entitlements_path: None,
            tweaks: Vec::new(),
            force_file_sharing: false,
            force_game_mode: false,
            force_pro_motion: false,
            force_liquid_glass: false,
            // Each app extension uses an App ID, and free accounts can only
            // register 10 of them every 7 days.
            register_app_extensions: false,
            mode: SigningMode::AppleAccount,
            action: PackageAction::Install,
        }
    }
}

impl AppPackage {
    pub(crate) fn app(&self) -> Option<KnownApp> {
        self.package.info.app
    }

    /// A new empty directory, removed with the package.
    pub(crate) fn work_directory(&self) -> Result<PathBuf> {
        Ok(tempfile::tempdir_in(self.directory.path())?.keep())
    }
}

/// Opens an `.ipa` or `.tipa` file.
#[uniffi::export]
pub async fn open_package(path: String) -> Result<Arc<AppPackage>> {
    runtime::spawn_blocking(move || async move {
        let directory =
            tempfile::Builder::new().prefix("Sideroad-").tempdir()?;
        let name = Path::new(&path).file_name().unwrap_or("App.ipa".as_ref());
        let copy = directory.path().join(name);
        std::fs::copy(&path, &copy)?;
        let package = Package::open(copy)?;
        Ok(Arc::new(AppPackage { package, directory }))
    })
    .await
}

/// How the app is signed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum SigningMode {
    /// With the development certificate of the selected Apple Account.
    AppleAccount,
    /// With an imported provisioning profile and the private key of its
    /// certificate.
    Profile,
    /// Ad hoc, for jailbroken devices with AppSync Unified.
    AdHoc,
    /// Changed but not signed, to be signed by another tool: exported
    /// only.
    Unsigned,
    /// Not modified nor signed again.
    Unmodified,
}

/// What to do with the signed app.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum PackageAction {
    /// Installs it on the device.
    Install,
    /// Saves it as an `.ipa` file.
    Export,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct SigningOptions {
    /// New name, or `None` to keep the original one.
    pub name: Option<String>,
    /// New bundle identifier, or `None` to keep the original one.
    pub bundle_identifier: Option<String>,
    /// New version, or `None` to keep the original one.
    pub version: Option<String>,
    /// Path to a new icon image.
    pub icon_path: Option<String>,
    /// Path to an entitlements plist, added to those of the profile (only
    /// with an Apple Account, without `register_app_extensions`).
    pub entitlements_path: Option<String>,
    /// Paths to the tweaks to inject (`.deb`, `.dylib`, `.framework`,
    /// `.bundle`, `.appex`).
    pub tweaks: Vec<String>,
    pub force_file_sharing: bool,
    pub force_game_mode: bool,
    pub force_pro_motion: bool,
    pub force_liquid_glass: bool,
    /// Registers the app extensions and embedded apps, not only the main
    /// app, with an Apple Account.
    pub register_app_extensions: bool,
    pub mode: SigningMode,
    pub action: PackageAction,
}

impl SigningOptions {
    /// The changes to make to the app, whose identifier gets the team as
    /// suffix, if any, unless the user chose one.
    pub(crate) fn changes(
        &self,
        identifier: &str,
        team: Option<&str>,
    ) -> Changes {
        let identifier = non_empty(&self.bundle_identifier).or_else(|| {
            team.map(|team| {
                sideroad_signing::bundle::identifier_for_team(identifier, team)
            })
        });
        Changes {
            name: non_empty(&self.name),
            identifier,
            version: non_empty(&self.version),
            icon: non_empty(&self.icon_path).map(PathBuf::from),
            file_sharing: self.force_file_sharing,
            game_mode: self.force_game_mode,
            pro_motion: self.force_pro_motion,
            liquid_glass: self.force_liquid_glass,
        }
    }

    /// Whether only the app is registered, with one profile: always for
    /// LiveContainer.
    pub(crate) fn single_profile(&self, app: Option<KnownApp>) -> bool {
        !self.register_app_extensions
            || app.is_some_and(KnownApp::needs_single_profile)
    }

    pub(crate) fn entitlements(&self) -> Option<PathBuf> {
        non_empty(&self.entitlements_path).map(PathBuf::from)
    }

    pub(crate) fn tweaks(&self) -> Vec<PathBuf> {
        self.tweaks.iter().map(PathBuf::from).collect()
    }
}

fn non_empty(value: &Option<String>) -> Option<String> {
    value.as_ref().filter(|v| !v.trim().is_empty()).cloned()
}

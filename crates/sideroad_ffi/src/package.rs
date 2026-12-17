use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use sideroad_utils::{
    Package, PlistInfoTrait, SignerApp, SignerInstallMode, SignerMode, SignerOptions,
};

use crate::error::{Result, SideroadError};
use crate::runtime;

/// An `.ipa` or `.tipa` file opened for signing.
///
/// The file is copied to a temporary directory, removed when the object is
/// released.
#[derive(uniffi::Object)]
pub struct AppPackage {
    package: Mutex<Option<Package>>,
    /// Defaults for this app (some apps, like LiveContainer, need specific
    /// options).
    defaults: SignerOptions,
}

impl AppPackage {
    /// Returns a copy of the underlying package.
    pub(crate) fn package(&self) -> Result<Package> {
        self.package
            .lock()
            .unwrap()
            .clone()
            // Only `None` while the object is dropped.
            .ok_or_else(|| SideroadError::unexpected("the package was already released"))
    }

    pub(crate) fn app(&self) -> SignerApp {
        self.defaults.app
    }
}

impl Drop for AppPackage {
    fn drop(&mut self) {
        if let Some(package) = self.package.lock().unwrap().take() {
            package.remove_package_stage();
        }
    }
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
    pub fn info(&self) -> Result<PackageInfo> {
        let package = self.package()?;
        Ok(PackageInfo {
            name: package.get_name().unwrap_or_default(),
            bundle_identifier: package.get_bundle_identifier().unwrap_or_default(),
            version: package.get_version().unwrap_or_default(),
            icon_png: package.app_icon_data.clone(),
            extension_count: package.extension_count().try_into().unwrap_or(u32::MAX),
        })
    }

    /// Recommended options for this app.
    pub fn default_options(&self) -> SigningOptions {
        SigningOptions::from(&self.defaults)
    }
}

/// Opens an `.ipa` or `.tipa` file.
#[uniffi::export]
pub async fn open_package(path: String) -> Result<Arc<AppPackage>> {
    runtime::spawn(async move {
        let package = tokio::task::spawn_blocking(move || Package::new(PathBuf::from(path)))
            .await
            .map_err(SideroadError::unexpected)??;

        let mut defaults = SignerOptions::default();
        package.load_into_signer_options(&mut defaults);
        // Each app extension uses an App ID, and free accounts can only
        // register 10 of them every 7 days.
        defaults.embedding.single_profile = true;

        Ok(Arc::new(AppPackage {
            package: Mutex::new(Some(package)),
            defaults,
        }))
    })
    .await
}

/// How the app is signed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum SigningMode {
    /// With the development certificate of the selected Apple Account.
    AppleAccount,
    /// Ad hoc, for jailbroken devices with AppSync Unified.
    AdHoc,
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
    /// Path to an entitlements plist (only without `register_app_extensions`).
    pub entitlements_path: Option<String>,
    /// Paths to the tweaks to inject (`.deb`, `.dylib`, `.framework`,
    /// `.bundle`, `.appex`).
    pub tweaks: Vec<String>,
    pub force_file_sharing: bool,
    pub force_game_mode: bool,
    pub force_pro_motion: bool,
    pub force_liquid_glass: bool,
    /// Registers the app extensions and embedded apps, not only the main app.
    pub register_app_extensions: bool,
    pub mode: SigningMode,
    pub action: PackageAction,
}

impl From<&SignerOptions> for SigningOptions {
    fn from(options: &SignerOptions) -> Self {
        Self {
            name: options.custom_name.clone(),
            bundle_identifier: options.custom_identifier.clone(),
            version: options.custom_version.clone(),
            icon_path: path_string(&options.custom_icon),
            entitlements_path: path_string(&options.custom_entitlements),
            tweaks: options
                .tweaks
                .iter()
                .flatten()
                .map(|p| p.to_string_lossy().into_owned())
                .collect(),
            force_file_sharing: options.features.support_file_sharing,
            force_game_mode: options.features.support_game_mode,
            force_pro_motion: options.features.support_pro_motion,
            force_liquid_glass: options.features.support_liquid_glass,
            register_app_extensions: !options.embedding.single_profile,
            mode: match options.mode {
                SignerMode::Pem => SigningMode::AppleAccount,
                SignerMode::Adhoc => SigningMode::AdHoc,
                SignerMode::None => SigningMode::Unmodified,
            },
            action: match options.install_mode {
                SignerInstallMode::Install => PackageAction::Install,
                SignerInstallMode::Export => PackageAction::Export,
            },
        }
    }
}

impl SigningOptions {
    /// Converts back to the signer options, for the given app.
    pub(crate) fn to_signer_options(&self, app: SignerApp) -> SignerOptions {
        let mut options = SignerOptions::new_for_app(app);
        options.custom_name = non_empty(&self.name);
        options.custom_identifier = non_empty(&self.bundle_identifier);
        options.custom_version = non_empty(&self.version);
        options.custom_icon = non_empty(&self.icon_path).map(PathBuf::from);
        options.custom_entitlements = non_empty(&self.entitlements_path).map(PathBuf::from);
        options.tweaks =
            (!self.tweaks.is_empty()).then(|| self.tweaks.iter().map(PathBuf::from).collect());
        options.features.support_file_sharing = self.force_file_sharing;
        options.features.support_game_mode = self.force_game_mode;
        options.features.support_pro_motion = self.force_pro_motion;
        options.features.support_liquid_glass = self.force_liquid_glass;
        options.embedding.single_profile = !self.register_app_extensions;
        options.mode = match self.mode {
            SigningMode::AppleAccount => SignerMode::Pem,
            SigningMode::AdHoc => SignerMode::Adhoc,
            SigningMode::Unmodified => SignerMode::None,
        };
        options.install_mode = match self.action {
            PackageAction::Install => SignerInstallMode::Install,
            PackageAction::Export => SignerInstallMode::Export,
        };
        options
    }
}

fn path_string(path: &Option<PathBuf>) -> Option<String> {
    path.as_ref().map(|p| p.to_string_lossy().into_owned())
}

fn non_empty(value: &Option<String>) -> Option<String> {
    value.as_ref().filter(|v| !v.trim().is_empty()).cloned()
}

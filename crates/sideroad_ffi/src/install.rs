use std::sync::Arc;

use sideroad_core::CertificateIdentity;
use sideroad_store::get_data_path;
use sideroad_utils::{Bundle, Signer, SignerInstallMode, SignerMode};

use crate::accounts::{self, CertificateResetConfirmation};
use crate::devices;
use crate::error::{Result, SideroadError};
use crate::package::{AppPackage, SigningOptions};
use crate::runtime;

/// Steps of an installation, in order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum InstallStep {
    CheckingAccount,
    RegisteringDevice,
    Extracting,
    Signing,
    /// Copying the app to the device (can take minutes over Wi-Fi).
    Sending,
    Installing,
    Exporting,
    Finished,
}

/// Receives the progress of an installation, from a background thread.
#[uniffi::export(with_foreign)]
pub trait InstallProgress: Send + Sync {
    /// `fraction` goes from 0 to 1.
    fn update(&self, step: InstallStep, fraction: f64);
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct InstallResult {
    /// For [`PackageAction::Export`](crate::package::PackageAction): the
    /// signed `.ipa`, in a temporary directory removed with the package.
    pub exported_path: Option<String>,
}

/// Signs the package with the options, then installs it on the device or
/// exports it.
///
/// Signing with an Apple Account uses the selected account. `device_id` is
/// required to install, and to register the device with the account.
#[uniffi::export]
pub async fn install_package(
    package: Arc<AppPackage>,
    options: SigningOptions,
    device_id: Option<u32>,
    progress: Arc<dyn InstallProgress>,
    confirmation: Arc<dyn CertificateResetConfirmation>,
) -> Result<InstallResult> {
    let device = device_id.map(devices::device).transpose()?;
    let mut options = options.to_signer_options(package.app());
    let source = package.package()?;

    runtime::spawn_blocking(move || async move {
        let report = |step, fraction| progress.update(step, fraction);

        let bundle: Bundle = match options.mode {
            SignerMode::Pem => {
                report(InstallStep::CheckingAccount, 0.05);
                let account = accounts::selected_account()?;
                let (session, team_id) = accounts::developer_session(&account).await?;

                let mut confirm = || runtime::wait_for(confirmation.confirm_certificate_reset());
                let identity = CertificateIdentity::new_with_session(
                    &session,
                    get_data_path(),
                    None,
                    &team_id,
                    false,
                    Some(&mut confirm),
                )
                .await?;

                if let Some(device) = &device {
                    report(InstallStep::RegisteringDevice, 0.15);
                    session
                        .qh_ensure_device(&team_id, &device.name, &device.udid)
                        .await?;
                }

                report(InstallStep::Extracting, 0.25);
                let bundle = source.get_package_bundle()?;

                report(InstallStep::Signing, 0.35);
                let mut signer = Signer::new(Some(identity), options.clone());
                signer.modify_bundle(&bundle, &Some(team_id.clone())).await?;
                signer
                    .register_bundle(&bundle, &session, &team_id, false)
                    .await?;
                signer.sign_bundle(&bundle).await?;
                options = signer.options.clone();
                bundle
            }
            SignerMode::Adhoc => {
                report(InstallStep::Extracting, 0.25);
                let bundle = source.get_package_bundle()?;

                report(InstallStep::Signing, 0.35);
                let mut signer = Signer::new(None, options.clone());
                signer.modify_bundle(&bundle, &None).await?;
                signer.sign_bundle(&bundle).await?;
                options = signer.options.clone();
                bundle
            }
            SignerMode::None => {
                report(InstallStep::Extracting, 0.25);
                source.get_package_bundle()?
            }
        };

        let mut result = InstallResult {
            exported_path: None,
        };

        match options.install_mode {
            SignerInstallMode::Install => {
                let device = device.ok_or(SideroadError::DeviceNotFound)?;

                if device.is_mac {
                    report(InstallStep::Installing, 0.8);
                    sideroad_utils::install_app_mac(&bundle.bundle_dir()).await?;
                } else {
                    report(InstallStep::Sending, 0.5);
                    let progress = progress.clone();
                    device
                        .install_app(&bundle.bundle_dir(), move |percent: i32| {
                            let progress = progress.clone();
                            async move {
                                let fraction = 0.6 + 0.4 * f64::from(percent.clamp(0, 100)) / 100.0;
                                progress.update(InstallStep::Installing, fraction);
                            }
                        })
                        .await?;

                    if options.app.supports_pairing_file() {
                        if let (Some(identifier), Some(path)) =
                            (options.custom_identifier.as_ref(), options.app.pairing_file_path())
                        {
                            if let Err(e) = device.install_pairing_record(identifier, path).await {
                                log::warn!("Cannot install the pairing file: {e}");
                            }
                        }
                    }
                }
            }
            SignerInstallMode::Export => {
                report(InstallStep::Exporting, 0.8);
                let path = source.get_archive_based_on_path(&bundle.bundle_dir())?;
                result.exported_path = Some(path.to_string_lossy().into_owned());
            }
        }

        report(InstallStep::Finished, 1.0);
        Ok(result)
    })
    .await
}

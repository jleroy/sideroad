use std::future;
use std::sync::{Arc, Mutex};

use futures::channel::oneshot;
use futures::future::{Either, select};

use sideroad_core::CertificateIdentity;
use sideroad_store::get_data_path;
use sideroad_utils::{
    Bundle, Device, Package, Signer, SignerInstallMode, SignerMode, SignerOptions,
};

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

/// Cancels an installation until its last step: installing the app, which
/// could be left half installed, or creating the exported file.
#[derive(uniffi::Object, Default)]
pub struct InstallCancellation {
    state: Mutex<CancellationState>,
}

#[derive(Default)]
struct CancellationState {
    cancelled: bool,
    /// The installation on the device has started.
    locked: bool,
    /// Wakes up the installation when it is cancelled.
    sender: Option<oneshot::Sender<()>>,
}

#[uniffi::export]
impl InstallCancellation {
    #[uniffi::constructor]
    pub fn new() -> Self {
        Self::default()
    }

    /// Cancels the installation. Returns false if it can no longer be
    /// cancelled.
    pub fn cancel(&self) -> bool {
        let mut state = self.state.lock().unwrap();
        if state.locked {
            return false;
        }
        state.cancelled = true;
        if let Some(sender) = state.sender.take() {
            sender.send(()).ok();
        }
        true
    }
}

impl InstallCancellation {
    /// Completes when the installation is cancelled.
    fn cancelled(&self) -> impl Future<Output = ()> + use<> {
        let (sender, receiver) = oneshot::channel();
        let mut state = self.state.lock().unwrap();
        if state.cancelled {
            sender.send(()).ok();
        } else {
            state.sender = Some(sender);
        }
        async move {
            // The sender is dropped without sending once the installation
            // can no longer be cancelled.
            if receiver.await.is_err() {
                future::pending::<()>().await;
            }
        }
    }

    /// Prevents cancelling from now on. Returns false if it is already
    /// cancelled.
    fn lock(&self) -> bool {
        let mut state = self.state.lock().unwrap();
        if !state.cancelled {
            state.locked = true;
            state.sender = None;
        }
        !state.cancelled
    }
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
///
/// Fails with [`SideroadError::Cancelled`] when `cancellation` is cancelled.
#[uniffi::export]
pub async fn install_package(
    package: Arc<AppPackage>,
    options: SigningOptions,
    device_id: Option<u32>,
    progress: Arc<dyn InstallProgress>,
    confirmation: Arc<dyn CertificateResetConfirmation>,
    cancellation: Arc<InstallCancellation>,
) -> Result<InstallResult> {
    let device = device_id.map(devices::device).transpose()?;
    let options = options.to_signer_options(package.app());
    let source = package.package()?;

    runtime::spawn_blocking(move || async move {
        let cancelled = cancellation.cancelled();
        let work = install(
            source,
            options,
            device,
            progress,
            confirmation,
            cancellation,
        );
        match select(Box::pin(work), Box::pin(cancelled)).await {
            Either::Left((result, _)) => result,
            Either::Right(_) => Err(SideroadError::Cancelled),
        }
    })
    .await
}

async fn install(
    source: Package,
    mut options: SignerOptions,
    device: Option<Device>,
    progress: Arc<dyn InstallProgress>,
    confirmation: Arc<dyn CertificateResetConfirmation>,
    cancellation: Arc<InstallCancellation>,
) -> Result<InstallResult> {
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
            signer
                .modify_bundle(&bundle, &Some(team_id.clone()))
                .await?;
            if let Err(error) = signer
                .register_bundle(&bundle, &session, &team_id, false)
                .await
            {
                return Err(match SideroadError::from(error) {
                    SideroadError::AppIdLimitReached { .. } => {
                        accounts::app_id_limit_reached(&account, &session, &team_id).await
                    }
                    error => error,
                });
            }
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
                if !cancellation.lock() {
                    return Err(SideroadError::Cancelled);
                }
                report(InstallStep::Installing, 0.8);
                sideroad_utils::install_app_mac(&bundle.bundle_dir()).await?;
            } else {
                report(InstallStep::Sending, 0.5);
                let progress = progress.clone();
                let cancellation = cancellation.clone();
                device
                    .install_app(&bundle.bundle_dir(), move |percent: i32| {
                        let progress = progress.clone();
                        // The device installs the app: too late to cancel.
                        cancellation.lock();
                        async move {
                            let fraction = 0.6 + 0.4 * f64::from(percent.clamp(0, 100)) / 100.0;
                            progress.update(InstallStep::Installing, fraction);
                        }
                    })
                    .await?;

                if options.app.supports_pairing_file() {
                    if let (Some(identifier), Some(path)) = (
                        options.custom_identifier.as_ref(),
                        options.app.pairing_file_path(),
                    ) {
                        if let Err(e) = device.install_pairing_record(identifier, path).await {
                            log::warn!("Cannot install the pairing file: {e}");
                        }
                    }
                }
            }
        }
        SignerInstallMode::Export => {
            // Creating the file can't stop midway.
            if !cancellation.lock() {
                return Err(SideroadError::Cancelled);
            }
            report(InstallStep::Exporting, 0.8);
            let path = source.get_archive_based_on_path(&bundle.bundle_dir())?;
            result.exported_path = Some(path.to_string_lossy().into_owned());
        }
    }

    report(InstallStep::Finished, 1.0);
    Ok(result)
}

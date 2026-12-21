use std::future;
use std::sync::{Arc, Mutex};

use futures::channel::oneshot;
use futures::future::{Either, select};

use sideroad_developer::{Session, TeamId};
use sideroad_signing::codesign::{self, Signature};
use sideroad_signing::{Bundle, KnownApp, SigningIdentity, registration};
use sideroad_utils::Device;

use crate::accounts::{self, AccountCredentials, Backend, SigningKeyStore};
use crate::devices;
use crate::error::{Result, SideroadError};
use crate::package::{AppPackage, PackageAction, SigningMode, SigningOptions};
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

/// The Apple Account and team that sign an app, with the store of their
/// private keys.
#[derive(uniffi::Record)]
pub struct SigningAccount {
    pub credentials: AccountCredentials,
    pub team_id: String,
    pub keys: Arc<dyn SigningKeyStore>,
}

#[uniffi::export]
impl Backend {
    /// Signs the package with the options, then installs it on the device or
    /// exports it.
    ///
    /// `account` is required to sign with an Apple Account. `device_id` is
    /// required to install, and to register the device with the account.
    ///
    /// Fails with [`SideroadError::Cancelled`] when `cancellation` is
    /// cancelled.
    pub async fn install_package(
        self: Arc<Self>,
        package: Arc<AppPackage>,
        options: SigningOptions,
        account: Option<SigningAccount>,
        device_id: Option<u32>,
        progress: Arc<dyn InstallProgress>,
        cancellation: Arc<InstallCancellation>,
    ) -> Result<InstallResult> {
        let device = device_id.map(devices::device).transpose()?;

        runtime::spawn_blocking(move || async move {
            let cancelled = cancellation.cancelled();
            let work = install(
                &self,
                &package,
                &options,
                account,
                device,
                progress,
                cancellation,
            );
            match select(Box::pin(work), Box::pin(cancelled)).await {
                Either::Left((result, _)) => result,
                Either::Right(_) => Err(SideroadError::Cancelled),
            }
        })
        .await
    }
}

async fn install(
    backend: &Backend,
    package: &AppPackage,
    options: &SigningOptions,
    account: Option<SigningAccount>,
    device: Option<Device>,
    progress: Arc<dyn InstallProgress>,
    cancellation: Arc<InstallCancellation>,
) -> Result<InstallResult> {
    let report = |step, fraction| progress.update(step, fraction);
    let app = package.app();

    let bundle = match options.mode {
        SigningMode::AppleAccount => {
            report(InstallStep::CheckingAccount, 0.05);
            let account = account.ok_or(SideroadError::NoAccount)?;
            let team_id = account.team_id.clone();
            let (session, team_name) = backend
                .developer_session(&account.credentials, &team_id)
                .await?;
            let identity = accounts::signing_identity(
                &session,
                &account.credentials,
                &team_id,
                Some(team_name.clone()),
                account.keys.as_ref(),
            )
            .await?;

            if let Some(device) = &device {
                report(InstallStep::RegisteringDevice, 0.15);
                ensure_device(&session, &team_id, device).await?;
            }

            report(InstallStep::Extracting, 0.25);
            let bundle = prepare(package, options, Some(&team_id))?;
            if let Some(app) = app.filter(|app| app.takes_certificate()) {
                embed_certificate(&bundle, app, &identity)?;
            }

            report(InstallStep::Signing, 0.35);
            let single_profile = options.single_profile(app);
            let plan =
                registration::plan(&bundle, &team_id, !single_profile, app)?;
            let team = TeamId(team_id.clone());
            let profiles = match registration::register(
                &session,
                &team,
                &plan,
                Some(&identity.serial_number),
            )
            .await
            {
                Ok(profiles) => profiles,
                Err(error) => {
                    return Err(match SideroadError::from(error) {
                        SideroadError::AppIdLimitReached { .. } => {
                            accounts::app_id_limit_reached(
                                &session,
                                &team_id,
                                Some(team_name),
                            )
                            .await
                        }
                        error => error,
                    });
                }
            };
            let entitlements =
                options.entitlements().filter(|_| single_profile);
            let signature = Signature::Team {
                identity: &identity,
                profiles: &profiles,
                entitlements: entitlements.as_deref(),
            };
            codesign::sign(&bundle, &signature)?;
            bundle
        }
        SigningMode::AdHoc => {
            report(InstallStep::Extracting, 0.25);
            let bundle = prepare(package, options, None)?;
            report(InstallStep::Signing, 0.35);
            codesign::sign(&bundle, &Signature::AdHoc)?;
            bundle
        }
        SigningMode::Unmodified => {
            report(InstallStep::Extracting, 0.25);
            package.package.extract(&package.work_directory()?)?
        }
    };

    let mut result = InstallResult {
        exported_path: None,
    };

    match options.action {
        PackageAction::Install => {
            let device = device.ok_or(SideroadError::DeviceNotFound)?;

            if device.is_mac {
                if !cancellation.lock() {
                    return Err(SideroadError::Cancelled);
                }
                report(InstallStep::Installing, 0.8);
                sideroad_utils::install_app_mac(&bundle.path).await?;
            } else {
                report(InstallStep::Sending, 0.5);
                let progress = progress.clone();
                let cancellation = cancellation.clone();
                device
                    .install_app(&bundle.path, move |percent: i32| {
                        let progress = progress.clone();
                        // The device installs the app: too late to cancel.
                        cancellation.lock();
                        async move {
                            let fraction = 0.6
                                + 0.4 * f64::from(percent.clamp(0, 100))
                                    / 100.0;
                            progress.update(InstallStep::Installing, fraction);
                        }
                    })
                    .await?;
            }
        }
        PackageAction::Export => {
            // Creating the file can't stop midway.
            if !cancellation.lock() {
                return Err(SideroadError::Cancelled);
            }
            report(InstallStep::Exporting, 0.8);
            let name = package.package.path.file_stem().unwrap_or_default();
            let mut path = package.work_directory()?.join(name);
            path.set_extension("ipa");
            sideroad_signing::package::archive(&bundle, &path)?;
            result.exported_path = Some(path.to_string_lossy().into_owned());
        }
    }

    report(InstallStep::Finished, 1.0);
    Ok(result)
}

/// Extracts the app and makes the changes of the options, `team` being the
/// team that registers it, if any.
fn prepare(
    package: &AppPackage,
    options: &SigningOptions,
    team: Option<&str>,
) -> Result<Bundle> {
    let bundle = package.package.extract(&package.work_directory()?)?;
    bundle.apply(&options.changes(&bundle.identifier()?, team))?;
    sideroad_signing::tweaks::inject(&bundle, &options.tweaks())?;
    Ok(bundle)
}

/// Gives the signing certificate to SideStore or AltStore, which sign apps
/// with it. Its password is the machine identifier, which they use to find
/// the certificate.
fn embed_certificate(
    bundle: &Bundle,
    app: KnownApp,
    identity: &SigningIdentity,
) -> Result<()> {
    let password = identity.machine_id.as_deref().unwrap_or_default();
    let pkcs12 = identity.pkcs12(password)?;
    bundle.embed_certificate(app, &identity.serial_number, &pkcs12)?;
    Ok(())
}

/// Registers the device in the team, unless it already is. An existing
/// device keeps its name.
async fn ensure_device(
    session: &Session,
    team_id: &str,
    device: &Device,
) -> Result<()> {
    let team = TeamId(team_id.to_owned());
    let devices = session.devices(&team).await?;
    if !devices
        .iter()
        .any(|d| d.udid.eq_ignore_ascii_case(&device.udid))
    {
        session
            .register_device(&team, &device.name, &device.udid)
            .await?;
    }
    Ok(())
}

/// Errors reported to Swift. The message is meant to be shown to the user.
#[derive(Debug, thiserror::Error, uniffi::Error)]
pub enum SideroadError {
    /// The operation was cancelled by the user.
    #[error("The operation was canceled.")]
    Cancelled,
    /// No device matches the given identifier: it was probably disconnected.
    #[error("The device is no longer connected.")]
    DeviceNotFound,
    /// No Apple Account is set up to sign apps.
    #[error("Add an Apple Account in the settings first.")]
    NoAccount,
    /// Apple no longer accepts the saved session of the account, such as
    /// after the anisette data was reset (Apple's error 1100): it must sign
    /// in again. The app knows which account it was.
    #[error("Your session has expired. Please sign in again and try again.")]
    SessionExpired,
    /// The free account registered its maximum of 10 App IDs in the last 7
    /// days (Apple's error 9120).
    #[error(
        "The team has registered the maximum of 10 App IDs in the last 7 days."
    )]
    AppIdLimitReached {
        /// Team that registered the App IDs, if known: empty otherwise.
        team_id: String,
        /// Name of the team, if known.
        team_name: Option<String>,
        /// When the next App ID expires, freeing up a place, if known.
        next_expiration: Option<std::time::SystemTime>,
    },
    /// The team has reached its limit of development certificates (Apple's
    /// error 7460): one must be revoked in the settings.
    #[error("The team has reached its limit of development certificates.")]
    CertificateLimitReached {
        /// Team of the certificates, if known: empty otherwise.
        team_id: String,
        /// Name of the team, if known.
        team_name: Option<String>,
    },
    /// The anisette server address doesn't start with `https://` or `http://`.
    #[error("Enter an address that starts with https://.")]
    InvalidAnisetteServer,
    /// The Apple Account has no team.
    #[error("This account has no team.")]
    NoTeam,
    /// The team chosen for signing is no longer available in the account.
    #[error("The team {team_id} is no longer available. Choose another team.")]
    TeamUnavailable { team_id: String },
    /// The custom entitlements file isn't a property list.
    #[error("The entitlements file isn't a valid property list.")]
    InvalidEntitlements,
    /// The provisioning profile doesn't allow some of the custom entitlements.
    #[error("The provisioning profile doesn't allow these entitlements: {}.", .entitlements.join(", "))]
    EntitlementsNotAllowed { entitlements: Vec<String> },
    /// No provisioning profile is chosen to sign the app.
    #[error("Import a provisioning profile in the settings first.")]
    NoProfile,
    /// The certificate file of an imported profile needs a password, and
    /// none was given.
    #[error("The certificate needs a password.")]
    CertificatePasswordRequired,
    #[error("The certificate password is incorrect.")]
    IncorrectCertificatePassword,
    /// The profile doesn't have the certificate of the private key.
    #[error("The provisioning profile doesn't match this certificate.")]
    ProfileMismatch,
    #[error("The provisioning profile has expired.")]
    ProfileExpired,
    #[error("The certificate has expired.")]
    CertificateExpired,
    /// The profile doesn't allow the device to install the app.
    #[error("The provisioning profile doesn't include this device.")]
    DeviceNotInProfile,
    /// Pairing files need iOS 17.4 or later.
    #[error("Pairing files need iOS 17.4 or later.")]
    PairingUnsupported,
    /// The app doesn't take a pairing file.
    #[error("This app does not take a pairing file.")]
    PairingFileNotTaken,
    /// The password of the account is incorrect (Apple's error -22406).
    #[error("The password is incorrect.")]
    IncorrectPassword,
    /// The account or the password is incorrect (Apple's error -20101).
    #[error("Your Apple Account or password is incorrect.")]
    IncorrectCredentials,
    /// Apple locked the account for security reasons (Apple's error
    /// -20209).
    #[error("This Apple Account is locked for security reasons.")]
    AccountLocked,
    /// Apple refused to provision this Mac, such as with error -29003.
    #[error("Apple refused the Anisette data of this Mac.")]
    AnisetteRejected,
    /// Apple's servers answered that they are unavailable (HTTP 502, 503 or
    /// 504), as happens during the two-factor code check.
    #[error("Apple's servers are temporarily unavailable.")]
    AppleUnavailable,
    /// Apple asks for a sign-in step that Sideroad doesn't support, such as
    /// `repair`.
    #[error("Apple asks for a step that Sideroad doesn't support: {step}.")]
    UnsupportedSignInStep { step: String },
    /// Apple refused to sign in, with a message written for the user in the
    /// locale sent to Apple.
    #[error("{message}")]
    AppleAuthentication { code: i64, message: String },
    /// The Anisette server couldn't be reached.
    #[error("Sideroad couldn't connect to the Anisette server.")]
    AnisetteServerUnreachable,
    /// Apple servers couldn't be reached.
    #[error("Sideroad couldn't connect to Apple servers.")]
    AppleServersUnreachable,
    /// The device has the maximum of 3 apps installed with a free Apple
    /// Account.
    #[error(
        "This device has reached the limit of 3 apps installed with a free Apple Account."
    )]
    FreeAppLimitReached,
    /// An app extension installed on the device already uses the bundle
    /// identifier of the app.
    #[error(
        "An app's extension installed on the device already uses this bundle identifier."
    )]
    BundleIdentifierConflict,
    /// A Mac app has the name of the app in the Applications folder, and
    /// the user didn't choose to replace it: it appeared after the question.
    #[error("A Mac app named “{name}” is already in the Applications folder.")]
    MacAppExists { name: String },
    /// The user didn't trust this Mac on the device: iOS refuses again at
    /// once until the cable is connected again.
    #[error("The device didn't trust this Mac.")]
    TrustDenied,
    /// The device must be unlocked to pair.
    #[error("The device is locked.")]
    DeviceLocked,
    /// The Mac app to replace couldn't go to the Trash: it is still there,
    /// and the app wasn't installed.
    #[error("“{path}” could not be moved to the Trash.")]
    MacAppNotTrashed { path: String },
    /// A background task stopped without finishing, such as after a panic.
    #[error("The operation stopped unexpectedly: {details}")]
    Unexpected { details: String },
    /// Any other failure.
    #[error("{message}")]
    Failed { message: String },
}

impl SideroadError {
    pub(crate) fn failed(message: impl ToString) -> Self {
        Self::Failed {
            message: message.to_string(),
        }
    }

    pub(crate) fn unexpected(details: impl ToString) -> Self {
        Self::Unexpected {
            details: details.to_string(),
        }
    }
}

impl From<sideroad_device::install::Error> for SideroadError {
    fn from(error: sideroad_device::install::Error) -> Self {
        use idevice::IdeviceError;
        use sideroad_device::install::Error;
        match error {
            Error::Installation(
                IdeviceError::ApplicationVerificationFailed(ref message),
            ) if message.contains(
                "maximum number of installed apps using a free developer \
                 profile",
            ) =>
            {
                Self::FreeAppLimitReached
            }
            Error::Installation(IdeviceError::UnknownErrorType(
                ref message,
            )) if message
                .starts_with("BundleIDConflictWithOtherIdentifier") =>
            {
                Self::BundleIdentifierConflict
            }
            error => Self::failed(describe(&error)),
        }
    }
}

impl From<sideroad_device::mac::Error> for SideroadError {
    fn from(error: sideroad_device::mac::Error) -> Self {
        match error {
            sideroad_device::mac::Error::NotAnIosApp(path) => {
                Self::MacAppExists {
                    name: path
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned(),
                }
            }
            sideroad_device::mac::Error::Trash { path, message } => {
                log::warn!("Cannot trash {}: {message}", path.display());
                Self::MacAppNotTrashed {
                    path: path.to_string_lossy().into_owned(),
                }
            }
            error => Self::failed(describe(&error)),
        }
    }
}

/// Apple's error for an incorrect two-factor code.
pub(crate) const INCORRECT_CODE: i64 = -21669;

/// The error and its sources, such as "The request to Apple failed: error
/// sending request".
fn describe(error: &dyn std::error::Error) -> String {
    let mut message = error.to_string();
    let mut source = error.source();
    while let Some(error) = source {
        message.push_str(": ");
        message.push_str(&error.to_string());
        source = error.source();
    }
    message
}

fn is_connection_failure(error: &reqwest::Error) -> bool {
    error.is_connect() || error.is_timeout()
}

impl From<sideroad_auth::anisette::Error> for SideroadError {
    fn from(error: sideroad_auth::anisette::Error) -> Self {
        use sideroad_auth::anisette::Error;
        use tokio_tungstenite::tungstenite::Error as WebSocket;
        match error {
            Error::InvalidServer => Self::InvalidAnisetteServer,
            Error::Timeout => Self::AnisetteServerUnreachable,
            Error::Network(ref e) if is_connection_failure(e) => {
                Self::AnisetteServerUnreachable
            }
            Error::WebSocket(WebSocket::Io(_)) => {
                Self::AnisetteServerUnreachable
            }
            Error::Apple { .. } => Self::AnisetteRejected,
            error => Self::failed(describe(&error)),
        }
    }
}

impl From<sideroad_auth::grandslam::Error> for SideroadError {
    fn from(error: sideroad_auth::grandslam::Error) -> Self {
        use sideroad_auth::grandslam::Error;
        match error {
            Error::Anisette(error) => error.into(),
            Error::Network(ref e) if is_connection_failure(e) => {
                Self::AppleServersUnreachable
            }
            Error::Http {
                status: 502 | 503 | 504,
            } => Self::AppleUnavailable,
            Error::Apple { code: -22406, .. } => Self::IncorrectPassword,
            Error::Apple { code: -20101, .. } => Self::IncorrectCredentials,
            Error::Apple { code: -20209, .. } => Self::AccountLocked,
            Error::Apple { code, message } => {
                Self::AppleAuthentication { code, message }
            }
            Error::UnsupportedStep(step) => {
                Self::UnsupportedSignInStep { step }
            }
            error => Self::failed(describe(&error)),
        }
    }
}

impl From<sideroad_developer::Error> for SideroadError {
    fn from(error: sideroad_developer::Error) -> Self {
        use sideroad_developer::Error;
        match error {
            Error::Anisette(error) => error.into(),
            Error::Network(ref e) if is_connection_failure(e) => {
                Self::AppleServersUnreachable
            }
            Error::Http {
                status: 502 | 503 | 504,
            } => Self::AppleUnavailable,
            Error::Apple { code: 1100, .. } => Self::SessionExpired,
            Error::Apple { code: 9120, .. } => Self::AppIdLimitReached {
                team_id: String::new(),
                team_name: None,
                next_expiration: None,
            },
            Error::Apple { code: 7460, .. } => Self::CertificateLimitReached {
                team_id: String::new(),
                team_name: None,
            },
            error => Self::failed(describe(&error)),
        }
    }
}

impl From<sideroad_signing::entitlements::Error> for SideroadError {
    fn from(error: sideroad_signing::entitlements::Error) -> Self {
        use sideroad_signing::entitlements::Error;
        match error {
            Error::InvalidFile(_) => Self::InvalidEntitlements,
            Error::NotAllowed(entitlements) => {
                Self::EntitlementsNotAllowed { entitlements }
            }
            error => Self::failed(describe(&error)),
        }
    }
}

impl From<sideroad_signing::identity::Error> for SideroadError {
    fn from(error: sideroad_signing::identity::Error) -> Self {
        use sideroad_signing::identity::Error;
        match error {
            Error::Developer(error) => error.into(),
            Error::CertificateLimitReached => Self::CertificateLimitReached {
                team_id: String::new(),
                team_name: None,
            },
            error => Self::failed(describe(&error)),
        }
    }
}

impl From<sideroad_signing::registration::Error> for SideroadError {
    fn from(error: sideroad_signing::registration::Error) -> Self {
        use sideroad_signing::registration::Error;
        match error {
            Error::Developer(error) => error.into(),
            Error::Entitlements(error) => error.into(),
            error => Self::failed(describe(&error)),
        }
    }
}

impl From<sideroad_signing::codesign::Error> for SideroadError {
    fn from(error: sideroad_signing::codesign::Error) -> Self {
        use sideroad_signing::codesign::Error;
        match error {
            Error::Entitlements(error) => error.into(),
            error => Self::failed(describe(&error)),
        }
    }
}

impl From<sideroad_signing::imported::Error> for SideroadError {
    fn from(error: sideroad_signing::imported::Error) -> Self {
        use sideroad_signing::imported::Error;
        match error {
            Error::PasswordRequired => Self::CertificatePasswordRequired,
            Error::IncorrectPassword => Self::IncorrectCertificatePassword,
            Error::Mismatch => Self::ProfileMismatch,
            Error::ProfileExpired => Self::ProfileExpired,
            Error::CertificateExpired => Self::CertificateExpired,
            error => Self::failed(describe(&error)),
        }
    }
}

/// Errors that only say what failed, with their sources.
macro_rules! described {
    ($($error:ty),* $(,)?) => {$(
        impl From<$error> for SideroadError {
            fn from(error: $error) -> Self {
                Self::failed(describe(&error))
            }
        }
    )*};
}

impl From<sideroad_device::pairing::Error> for SideroadError {
    fn from(error: sideroad_device::pairing::Error) -> Self {
        use sideroad_device::pairing::Error;
        match error {
            Error::Denied => Self::TrustDenied,
            Error::Locked => Self::DeviceLocked,
            error => Self::failed(describe(&error)),
        }
    }
}

described!(
    sideroad_signing::bundle::Error,
    sideroad_signing::package::Error,
    sideroad_signing::profile::Error,
    sideroad_signing::tweaks::Error,
);

impl From<std::io::Error> for SideroadError {
    fn from(error: std::io::Error) -> Self {
        Self::failed(error)
    }
}

pub(crate) type Result<T, E = SideroadError> = std::result::Result<T, E>;

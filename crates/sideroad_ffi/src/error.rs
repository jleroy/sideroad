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
    /// No account matches the given identifier.
    #[error("The account was not found.")]
    AccountNotFound,
    /// Apple no longer accepts the saved session of the account, such as
    /// after the anisette data was reset (Apple's error 1100): it must sign
    /// in again.
    #[error("Your session for “{email}” has expired. Please sign in again and try again.")]
    SessionExpired {
        /// Account whose session expired, if known: empty otherwise.
        account_id: String,
        /// Name of the account, if known.
        email: String,
    },
    /// The free account registered its maximum of 10 App IDs in the last 7
    /// days (Apple's error 9120).
    #[error("The team has registered the maximum of 10 App IDs in the last 7 days.")]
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
    /// The certificate has no private key to export.
    #[error("The certificate could not be exported.")]
    CertificateExportFailed,
    /// The custom entitlements file isn't a property list.
    #[error("The entitlements file isn't a valid property list.")]
    InvalidEntitlements,
    /// The provisioning profile doesn't allow some of the custom entitlements.
    #[error("The provisioning profile doesn't allow these entitlements: {}.", .entitlements.join(", "))]
    EntitlementsNotAllowed { entitlements: Vec<String> },
    /// Pairing files need iOS 17.4 or later.
    #[error("Pairing files need iOS 17.4 or later.")]
    PairingUnsupported,
    /// The app doesn't take a pairing file.
    #[error("This app does not take a pairing file.")]
    PairingFileNotTaken,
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
    #[error("This device has reached the limit of 3 apps installed with a free Apple Account.")]
    FreeAppLimitReached,
    /// An app extension installed on the device already uses the bundle
    /// identifier of the app.
    #[error("An app's extension installed on the device already uses this bundle identifier.")]
    BundleIdentifierConflict,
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

    /// Tells which account an expired session belongs to.
    pub(crate) fn for_account(self, account: &sideroad_store::GsaAccount) -> Self {
        match self {
            Self::SessionExpired { .. } => Self::SessionExpired {
                account_id: account.adsid().clone(),
                email: account.email().clone(),
            },
            error => error,
        }
    }

    pub(crate) fn unexpected(details: impl ToString) -> Self {
        Self::Unexpected {
            details: details.to_string(),
        }
    }
}

impl From<sideroad_utils::Error> for SideroadError {
    fn from(error: sideroad_utils::Error) -> Self {
        match error {
            sideroad_utils::Error::Core(error) => error.into(),
            sideroad_utils::Error::Idevice(
                idevice::IdeviceError::ApplicationVerificationFailed(message),
            ) if message
                .contains("maximum number of installed apps using a free developer profile") =>
            {
                Self::FreeAppLimitReached
            }
            sideroad_utils::Error::Idevice(idevice::IdeviceError::UnknownErrorType(message))
                if message.starts_with("BundleIDConflictWithOtherIdentifier") =>
            {
                Self::BundleIdentifierConflict
            }
            sideroad_utils::Error::InvalidEntitlements => Self::InvalidEntitlements,
            sideroad_utils::Error::EntitlementsNotAllowed(entitlements) => {
                Self::EntitlementsNotAllowed { entitlements }
            }
            error => Self::failed(error),
        }
    }
}

impl From<sideroad_core::Error> for SideroadError {
    fn from(error: sideroad_core::Error) -> Self {
        match error {
            sideroad_core::Error::DeveloperApi {
                result_code: 9120, ..
            } => Self::AppIdLimitReached {
                team_id: String::new(),
                team_name: None,
                next_expiration: None,
            },
            sideroad_core::Error::DeveloperApi {
                result_code: 1100, ..
            } => Self::SessionExpired {
                account_id: String::new(),
                email: String::new(),
            },
            sideroad_core::Error::CertificateLimitReached => Self::CertificateLimitReached {
                team_id: String::new(),
                team_name: None,
            },
            sideroad_core::Error::AppleAuthentication(code, message) => {
                Self::AppleAuthentication { code, message }
            }
            sideroad_core::Error::AnisetteTimeout => Self::AnisetteServerUnreachable,
            sideroad_core::Error::Anisette(_) if error.is_connection_failure() => {
                Self::AnisetteServerUnreachable
            }
            error if error.is_connection_failure() => Self::AppleServersUnreachable,
            error => Self::failed(error),
        }
    }
}

impl From<std::io::Error> for SideroadError {
    fn from(error: std::io::Error) -> Self {
        Self::failed(error)
    }
}

pub(crate) type Result<T, E = SideroadError> = std::result::Result<T, E>;

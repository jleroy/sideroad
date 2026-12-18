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
    /// No account matches the given email address.
    #[error("The account was not found.")]
    AccountNotFound,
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

impl From<sideroad_utils::Error> for SideroadError {
    fn from(error: sideroad_utils::Error) -> Self {
        match error {
            sideroad_utils::Error::Core(error) => error.into(),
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
            sideroad_core::Error::AppleAuthentication(code, message) => {
                Self::AppleAuthentication { code, message }
            }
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

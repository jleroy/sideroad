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
}

impl From<sideroad_utils::Error> for SideroadError {
    fn from(error: sideroad_utils::Error) -> Self {
        match error {
            sideroad_utils::Error::Core(error) => error.into(),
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

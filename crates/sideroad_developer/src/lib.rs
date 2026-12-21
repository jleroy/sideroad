//! Client of Apple's developer services (`developerservices2.apple.com`),
//! as Xcode uses them: the v1 API, and the old QH65B2 API only where v1 lacks
//! the information.

pub mod app_groups;
pub mod app_ids;
pub mod capabilities;
pub mod certificates;
pub mod devices;
pub mod profiles;
pub mod teams;
mod transport;

#[cfg(any(test, feature = "testing"))]
pub mod testing;

use std::fmt;
use std::sync::Arc;

use sideroad_auth::{Adsid, Anisette, GsToken, Locale};

pub use transport::Error;

const URL: &str = "https://developerservices2.apple.com/services";

macro_rules! identifier {
    ($($(#[$doc:meta])* $name:ident),* $(,)?) => {$(
        $(#[$doc])*
        #[derive(Clone, Debug, PartialEq, Eq, Hash)]
        pub struct $name(pub String);

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }
    )*};
}

identifier!(
    /// Team, such as `L8N4MTPYJG`.
    TeamId,
    /// App ID (`bundleIds` in v1), not its bundle identifier.
    AppIdId,
    DeviceId,
    CertificateId,
    ProfileId,
    AppGroupId,
);

/// A signed-in account talking to the developer services. Cheap to clone.
#[derive(Clone)]
pub struct Session {
    http: reqwest::Client,
    anisette: Arc<Anisette>,
    locale: Locale,
    adsid: Adsid,
    gs_token: GsToken,
    url: String,
}

impl Session {
    pub fn new(
        http: reqwest::Client,
        anisette: Arc<Anisette>,
        locale: Locale,
        adsid: Adsid,
        gs_token: GsToken,
    ) -> Self {
        Self {
            http,
            anisette,
            locale,
            adsid,
            gs_token,
            url: URL.to_owned(),
        }
    }

    #[cfg(any(test, feature = "testing"))]
    fn with_url(mut self, url: String) -> Self {
        self.url = url;
        self
    }
}

//! Signs in to Apple Accounts: Anisette data from a remote anisette-v3
//! server, then GrandSlam (`gsa.apple.com`): SRP, two-factor codes and the
//! token of the developer services.

pub mod anisette;
pub mod grandslam;
mod locale;

/// Fake servers for the tests.
#[cfg(any(test, feature = "testing"))]
pub mod testing;

pub use anisette::{Anisette, Identity, IdentityStore};
pub use grandslam::{Challenge, CodeMethod, GrandSlam, SignIn, SignedIn};
pub use locale::Locale;

/// Identifier of an Apple Account (`adsid`): stable, whatever was typed to
/// sign in.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Adsid(pub String);

/// Token of the developer services, sent in `X-Apple-GS-Token`.
#[derive(Clone, PartialEq, Eq)]
pub struct GsToken(pub String);

/// HTTP client for Anisette servers and Apple: Apple's servers expect
/// header names in title case.
pub fn http_client() -> reqwest::Result<reqwest::Client> {
    reqwest::Client::builder()
        .http1_title_case_headers()
        .build()
}

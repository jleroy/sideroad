//! Swift bindings for the Sideroad macOS app, generated with UniFFI.
//!
//! This crate exposes a small, UI-oriented API over `sideroad_auth`,
//! `sideroad_developer`, `sideroad_signing` and `sideroad_device`.
//! Long-running operations are `async` on the Swift side and run on a shared
//! Tokio runtime.

mod accounts;
mod devices;
mod error;
mod install;
mod package;
mod pairing;
mod profiles;
mod runtime;

pub use error::SideroadError;

uniffi::setup_scaffolding!();

/// Prepares the library: logging and the TLS crypto provider.
///
/// Call it once, when the app starts, before any other function.
#[uniffi::export]
pub fn initialize() {
    let _ = env_logger::Builder::from_env(
        env_logger::Env::default().default_filter_or("info"),
    )
    .try_init();
    let _ = rustls::crypto::ring::default_provider().install_default();
}

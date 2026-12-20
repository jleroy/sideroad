//! Swift bindings for the Sideroad macOS app, generated with UniFFI.
//!
//! This crate exposes a small, UI-oriented API over `sideroad_core`,
//! `sideroad_utils` and `sideroad_store`. Long-running operations are `async`
//! on the Swift side and run on a shared Tokio runtime.

mod accounts;
mod devices;
mod error;
mod install;
mod package;
mod pairing;
mod runtime;

pub use error::SideroadError;

uniffi::setup_scaffolding!();

/// Prepares the library: logging, the TLS crypto provider and the locale sent
/// to Apple, such as `fr_FR`, so that Apple writes its messages in the app's
/// language.
///
/// Call it once, when the app starts, before any other function.
#[uniffi::export]
pub fn initialize(locale: String) {
    sideroad_core::set_locale(&locale);
    let _ = env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info"))
        .try_init();
    let _ = rustls::crypto::ring::default_provider().install_default();
}

/// Returns the directory holding the anisette data and the pairing records.
#[uniffi::export]
pub fn data_directory() -> String {
    sideroad_store::get_data_path()
        .to_string_lossy()
        .into_owned()
}

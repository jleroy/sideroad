//! Prepares iOS apps for signing, registers them with a team and signs
//! them: packages, bundles, changes, tweaks, signing identity,
//! provisioning and code signature, also with imported provisioning
//! profiles.

pub mod apps;
pub mod bundle;
pub mod codesign;
pub mod entitlements;
pub mod identity;
pub mod imported;
pub mod package;
pub mod profile;
pub mod registration;
pub mod tweaks;

#[cfg(test)]
mod testing;

pub use apps::KnownApp;
pub use bundle::{Bundle, BundleKind};
pub use identity::SigningIdentity;
pub use package::{Package, PackageInfo};
pub use profile::Profile;

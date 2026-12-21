//! Apps that need special care when signed.

/// An app that Sideroad signs differently.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KnownApp {
    /// SideStore, which refreshes its apps with the certificate it is given.
    SideStore,
    /// AltStore, like SideStore.
    AltStore,
    /// LiveContainer: its apps run inside it, under one App ID.
    LiveContainer,
    /// LiveContainer with SideStore built in, as `SideStoreApp.framework`.
    LiveContainerAndSideStore,
}

/// Bundle identifiers, which sideloaded copies often extend with a suffix
/// such as the team: `com.SideStore.SideStore.XXXXXXXXXX`.
const IDENTIFIERS: &[(&str, KnownApp)] = &[
    ("com.SideStore.SideStore", KnownApp::SideStore),
    ("com.rileytestut.AltStore", KnownApp::AltStore),
    ("com.kdt.livecontainer", KnownApp::LiveContainer),
];

/// The framework that LiveContainer embeds SideStore in.
pub const SIDESTORE_FRAMEWORK: &str = "SideStoreApp.framework";

impl KnownApp {
    /// The app with this bundle identifier. `embeds_sidestore` tells
    /// whether the app contains `SideStoreApp.framework`.
    pub fn detect(identifier: &str, embeds_sidestore: bool) -> Option<Self> {
        if embeds_sidestore {
            return Some(Self::LiveContainerAndSideStore);
        }
        IDENTIFIERS.iter().find_map(|&(known, app)| {
            let suffixed = identifier
                .strip_prefix(known)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'));
            suffixed.then_some(app)
        })
    }

    /// Whether its app extensions can't have their own App IDs: they run
    /// inside the app.
    pub fn needs_single_profile(self) -> bool {
        matches!(self, Self::LiveContainer | Self::LiveContainerAndSideStore)
    }

    /// Whether it gets the signing certificate, to sign apps itself.
    pub fn takes_certificate(self) -> bool {
        matches!(
            self,
            Self::SideStore | Self::AltStore | Self::LiveContainerAndSideStore
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_apps_and_their_suffixed_copies() {
        let detect = |id| KnownApp::detect(id, false);
        assert_eq!(
            detect("com.SideStore.SideStore"),
            Some(KnownApp::SideStore)
        );
        assert_eq!(
            detect("com.SideStore.SideStore.ABCDE12345"),
            Some(KnownApp::SideStore)
        );
        assert_eq!(detect("com.SideStore.SideStoreX"), None);
        assert_eq!(detect("com.example.app"), None);
        assert_eq!(
            KnownApp::detect("com.kdt.livecontainer", true),
            Some(KnownApp::LiveContainerAndSideStore)
        );
    }

    #[test]
    fn tells_how_each_app_is_signed() {
        assert!(KnownApp::LiveContainer.needs_single_profile());
        assert!(!KnownApp::SideStore.needs_single_profile());
        assert!(KnownApp::AltStore.takes_certificate());
        assert!(!KnownApp::LiveContainer.takes_certificate());
    }
}

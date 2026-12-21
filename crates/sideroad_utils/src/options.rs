//! Apps that Sideroad knows, for their pairing file.

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignerAppReal {
    pub app: SignerApp,
    pub bundle_id: Option<String>,
}

impl SignerAppReal {
    pub fn from_bundle_identifier(identifier: Option<&str>) -> Self {
        let app = SignerApp::from_bundle_identifier(identifier);
        Self {
            app,
            bundle_id: identifier.map(|s| s.to_string()),
        }
    }

    pub fn from_bundle_identifier_and_name(identifier: Option<&str>, name: Option<&str>) -> Self {
        let app = SignerApp::from_bundle_identifier_or_name(identifier, name);
        Self {
            app,
            bundle_id: identifier.map(|s| s.to_string()),
        }
    }
}

/// Supported app types.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignerApp {
    Default,
    Antrag,
    Feather,
    Protokolle,
    AltStore,
    SideStore,
    LiveContainer,
    LiveContainerAndSideStore,
    StikDebug,
    SparseBox,
    EnsWilde,
    ByeTunes,
    StikStore,
    Reynard,
    Ksign,
    AutoCapture,
}

impl std::fmt::Display for SignerApp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        use SignerApp::*;
        let name = match self {
            Default => "Default",
            Antrag => "Antrag",
            Feather => "Feather",
            Protokolle => "Protokolle",
            AltStore => "AltStore",
            SideStore => "SideStore",
            LiveContainer | LiveContainerAndSideStore => "LiveContainer",
            StikDebug => "StikDebug",
            SparseBox => "SparseBox",
            EnsWilde => "EnsWilde",
            ByeTunes => "ByeTunes",
            StikStore => "StikStore",
            Reynard => "Reynard",
            Ksign => "Ksign",
            AutoCapture => "Dev Auto Capture",
        };
        write!(f, "{}", name)
    }
}

impl SignerApp {
    pub fn from_bundle_identifier(identifier: Option<impl AsRef<str>>) -> Self {
        let id = match identifier {
            Some(id) => id.as_ref().to_owned(),
            None => return SignerApp::Default,
        };

        const KNOWN_APPS: &[(&str, SignerApp)] = &[
            ("com.kdt.livecontainer", SignerApp::LiveContainer),
            ("thewonderofyou.syslog", SignerApp::Protokolle),
            ("thewonderofyou.antrag2", SignerApp::Antrag),
            ("thewonderofyou.Feather", SignerApp::Feather),
            ("com.SideStore.SideStore", SignerApp::SideStore),
            ("com.rileytestut.AltStore", SignerApp::AltStore),
            ("com.stik.sj", SignerApp::StikDebug),
            ("com.kdt.SparseBox", SignerApp::SparseBox),
            ("com.yangjiii.EnsWilde", SignerApp::EnsWilde),
            ("com.EduAlexxis.MusicManager", SignerApp::ByeTunes),
            ("me.stik.store", SignerApp::StikStore),
            ("app.stik.store", SignerApp::StikStore),
            ("com.minh-ton.Reynard", SignerApp::Reynard),
            ("nya.asami.ksign", SignerApp::Ksign),
            ("com.halfeatentoast.devcapture", SignerApp::AutoCapture),
        ];

        // Sideloaded copies often have a suffix, such as the team ID:
        // `com.SideStore.SideStore.XXXXXXXXXX`.
        for &(known_id, app) in KNOWN_APPS {
            if id == known_id || id.starts_with(&format!("{known_id}.")) {
                return app;
            }
        }

        SignerApp::Default
    }

    pub fn from_bundle_identifier_or_name(
        identifier: Option<impl AsRef<str>>,
        name: Option<impl AsRef<str>>,
    ) -> Self {
        let app = Self::from_bundle_identifier(identifier);
        if app != SignerApp::Default {
            return app;
        }

        let name = match name {
            Some(name) => name.as_ref().to_owned(),
            None => return SignerApp::Default,
        };

        let normalized = name
            .to_ascii_lowercase()
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .collect::<String>();

        const KNOWN_APP_NAMES: &[(&str, SignerApp)] = &[
            ("livecontainer", SignerApp::LiveContainer),
            ("sidestore", SignerApp::SideStore),
            ("altstore", SignerApp::AltStore),
            ("feather", SignerApp::Feather),
            ("antrag", SignerApp::Antrag),
            ("protokolle", SignerApp::Protokolle),
            ("stikdebug", SignerApp::StikDebug),
            ("sparsebox", SignerApp::SparseBox),
            ("enswilde", SignerApp::EnsWilde),
            ("byetunes", SignerApp::ByeTunes),
            ("stikstore", SignerApp::StikStore),
            ("reynard", SignerApp::Reynard),
            ("ksign", SignerApp::Ksign),
            ("devautocapture", SignerApp::AutoCapture),
        ];

        // The whole name must match: another app could contain it.
        for &(known_name, app) in KNOWN_APP_NAMES {
            if normalized == known_name {
                return app;
            }
        }

        SignerApp::Default
    }

    pub fn supports_pairing_file(&self) -> bool {
        use SignerApp::*;
        !matches!(self, Default | LiveContainer | AltStore)
    }

    pub fn supports_pairing_file_alt(&self) -> bool {
        use SignerApp::*;
        !matches!(self, Default | AltStore)
    }

    pub fn pairing_file_path(&self) -> Option<&'static str> {
        use SignerApp::*;
        match self {
            Antrag | Feather | Protokolle | StikDebug | SparseBox | EnsWilde | StikStore
            | Reynard | Ksign => Some("/Documents/pairingFile.plist"),
            SideStore => Some("/Documents/ALTPairingFile.mobiledevicepairing"),
            LiveContainerAndSideStore | LiveContainer => {
                Some("/Documents/SideStore/Documents/ALTPairingFile.mobiledevicepairing")
            }
            ByeTunes => Some("/Documents/pairing file/pairingFile.plist"),
            AutoCapture => Some("/Documents/rpPairingFile.plist"),
            _ => None,
        }
    }
}

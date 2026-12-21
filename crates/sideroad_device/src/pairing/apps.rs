//! The apps that take a pairing file, and where they read it.

use idevice::IdeviceService;
use idevice::installation_proxy::InstallationProxyClient;
use idevice::springboardservices::SpringBoardServicesClient;
use plist::Value;

use super::Error;
use crate::{Device, OsVersion};

/// An app that takes a pairing file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PairingApp {
    ByeTunes,
    Feather,
    Ksign,
    LiveContainer,
    SideStore,
    StikDebug,
}

impl PairingApp {
    /// In the order they are listed.
    pub const ALL: [Self; 6] = [
        Self::ByeTunes,
        Self::Feather,
        Self::Ksign,
        Self::LiveContainer,
        Self::SideStore,
        Self::StikDebug,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::ByeTunes => "ByeTunes",
            Self::Feather => "Feather",
            Self::Ksign => "Ksign",
            Self::LiveContainer => "LiveContainer",
            Self::SideStore => "SideStore",
            Self::StikDebug => "StikDebug",
        }
    }

    fn bundle_identifier(self) -> &'static str {
        match self {
            Self::ByeTunes => "com.EduAlexxis.MusicManager",
            Self::Feather => "thewonderofyou.Feather",
            Self::Ksign => "nya.asami.ksign",
            Self::LiveContainer => "com.kdt.livecontainer",
            Self::SideStore => "com.SideStore.SideStore",
            Self::StikDebug => "com.stik.sj",
        }
    }

    /// The app with this bundle identifier, or else this name: sideloaded
    /// copies often have another identifier.
    pub fn detect(bundle_identifier: &str, name: Option<&str>) -> Option<Self> {
        let by_identifier = Self::ALL.into_iter().find(|app| {
            let known = app.bundle_identifier();
            // Such as `com.SideStore.SideStore.TEAMID`.
            bundle_identifier == known
                || bundle_identifier
                    .strip_prefix(known)
                    .is_some_and(|rest| rest.starts_with('.'))
        });
        by_identifier.or_else(|| {
            let name: String = name?
                .chars()
                .filter(char::is_ascii_alphanumeric)
                .collect::<String>()
                .to_ascii_lowercase();
            // The whole name must match: other apps could contain it.
            Self::ALL
                .into_iter()
                .find(|app| app.name().to_ascii_lowercase() == name)
        })
    }

    /// First iOS version on which the app takes a remote pairing record,
    /// the only kind Sideroad writes.
    pub fn minimum_os_version(self) -> OsVersion {
        match self {
            // Reads a lockdown pairing record before iOS 26.4.
            Self::ByeTunes => OsVersion::new(26, 4),
            _ => OsVersion::new(17, 4),
        }
    }

    /// Where the app reads its pairing file on this iOS version, in its
    /// documents.
    pub fn pairing_file_path(
        self,
        os_version: OsVersion,
    ) -> Option<&'static str> {
        if os_version < self.minimum_os_version() {
            return None;
        }
        Some(match self {
            // SideStore 0.7 and later, also inside LiveContainer.
            Self::SideStore => "/Documents/ALTPairingFile.mobiledevicepairing",
            Self::LiveContainer => {
                "/Documents/SideStore/Documents/ALTPairingFile.mobiledevicepairing"
            }
            Self::Feather | Self::Ksign | Self::StikDebug => {
                "/Documents/pairingFile.plist"
            }
            Self::ByeTunes => "/Documents/pairing file/rpPairingFile.plist",
        })
    }
}

/// A copy of an app that takes a pairing file, installed on the device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledApp {
    pub app: PairingApp,
    pub bundle_identifier: String,
    /// PNG icon, if the device gave it.
    pub icon_png: Option<Vec<u8>>,
}

/// The apps installed on the device that take a pairing file, by app then
/// bundle identifier.
pub async fn installed_apps(
    device: &Device,
) -> Result<Vec<InstalledApp>, Error> {
    let provider = device.provider();
    let mut proxy = InstallationProxyClient::connect(&provider)
        .await
        .map_err(Error::Apps)?;
    let apps = proxy
        .get_apps(Some("User"), None)
        .await
        .map_err(Error::Apps)?;
    let mut installed: Vec<_> = apps
        .into_iter()
        .filter_map(|(bundle_identifier, info)| {
            let app = PairingApp::detect(&bundle_identifier, name(&info))?;
            Some(InstalledApp {
                app,
                bundle_identifier,
                icon_png: None,
            })
        })
        .collect();
    installed.sort_by(|a, b| {
        (a.app, &a.bundle_identifier).cmp(&(b.app, &b.bundle_identifier))
    });

    // Icons are a nicety: the list doesn't need them.
    if let Ok(mut springboard) =
        SpringBoardServicesClient::connect(&provider).await
    {
        for app in &mut installed {
            app.icon_png = springboard
                .get_icon_pngdata(app.bundle_identifier.clone())
                .await
                .ok();
        }
    }
    Ok(installed)
}

/// Name of an app in the Info.plist that installd reports.
fn name(info: &Value) -> Option<&str> {
    let info = info.as_dictionary()?;
    ["CFBundleDisplayName", "CFBundleName", "CFBundleExecutable"]
        .into_iter()
        .find_map(|key| info.get(key).and_then(Value::as_string))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Udid;
    use crate::testing::{FakeDevice, FakeUsbmuxd};

    #[test]
    fn detects_the_apps() {
        for app in PairingApp::ALL {
            let identifier = app.bundle_identifier();
            assert_eq!(PairingApp::detect(identifier, None), Some(app));
            let copy = format!("{identifier}.L8N4MTPYJG");
            assert_eq!(PairingApp::detect(&copy, None), Some(app));
        }
        let detect = |name| PairingApp::detect("com.example.app", name);
        assert_eq!(detect(Some("Side Store")), Some(PairingApp::SideStore));
        assert_eq!(detect(Some("SideStore Lite")), None);
        assert_eq!(detect(None), None);
        assert_eq!(PairingApp::detect("com.stik.sjx", None), None);
    }

    #[test]
    fn knows_where_apps_read_their_file() {
        let ios = |major, minor| OsVersion::new(major, minor);
        let path = PairingApp::pairing_file_path;
        assert_eq!(path(PairingApp::SideStore, ios(17, 3)), None);
        assert_eq!(
            path(PairingApp::SideStore, ios(17, 4)),
            Some("/Documents/ALTPairingFile.mobiledevicepairing")
        );
        assert!(
            path(PairingApp::LiveContainer, ios(18, 0))
                .unwrap()
                .starts_with("/Documents/SideStore/")
        );
        for app in [
            PairingApp::Feather,
            PairingApp::Ksign,
            PairingApp::StikDebug,
        ] {
            assert_eq!(
                path(app, ios(26, 0)),
                Some("/Documents/pairingFile.plist")
            );
        }
        assert_eq!(path(PairingApp::ByeTunes, ios(26, 3)), None);
        assert_eq!(
            path(PairingApp::ByeTunes, ios(26, 4)),
            Some("/Documents/pairing file/rpPairingFile.plist")
        );
        let names: Vec<_> = PairingApp::ALL.map(PairingApp::name).into();
        assert_eq!(
            names,
            [
                "ByeTunes",
                "Feather",
                "Ksign",
                "LiveContainer",
                "SideStore",
                "StikDebug"
            ]
        );
    }

    #[test]
    fn reads_the_names_of_the_apps() {
        let info = |pairs: &[(&str, &str)]| {
            Value::Dictionary(
                pairs
                    .iter()
                    .map(|(k, v)| ((*k).to_owned(), Value::from(*v)))
                    .collect(),
            )
        };
        let both = info(&[("CFBundleName", "B"), ("CFBundleDisplayName", "D")]);
        assert_eq!(name(&both), Some("D"));
        assert_eq!(name(&info(&[("CFBundleExecutable", "E")])), Some("E"));
        assert_eq!(name(&Value::from("not a dictionary")), None);
    }

    #[tokio::test]
    async fn reports_what_failed() {
        let usbmuxd = FakeUsbmuxd::start(vec![FakeDevice::usb(1, "A")]);
        let device = usbmuxd.usbmuxd.device(&Udid("A".into())).await.unwrap();
        // The fake device only has a lockdown service.
        assert!(matches!(installed_apps(&device).await, Err(Error::Apps(_))));
    }
}

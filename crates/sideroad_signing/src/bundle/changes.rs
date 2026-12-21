//! Changes the user asks for: name, identifier, version, icon and
//! features.

use std::fs;
use std::path::PathBuf;

use plist::{Dictionary, Value};

use super::{Bundle, Error};
use crate::KnownApp;

/// What to change in an app. `None` and `false` keep the app as it is.
#[derive(Clone, Debug, Default)]
pub struct Changes {
    pub name: Option<String>,
    /// The new bundle identifier of the app: its nested apps get it as
    /// prefix.
    pub identifier: Option<String>,
    pub version: Option<String>,
    /// An image, resized to the sizes of the Home Screen.
    pub icon: Option<PathBuf>,
    /// Shows the documents of the app in the Files app.
    pub file_sharing: bool,
    pub game_mode: bool,
    /// 120 Hz on iPhones with ProMotion.
    pub pro_motion: bool,
    /// The design of iOS 26: the app pretends to be built with its SDK.
    pub liquid_glass: bool,
}

/// `identifier` with the team as suffix, as Sideroad registers apps: an
/// App ID is unique among all teams. An identifier that already has it,
/// such as an app signed before, is kept.
pub fn identifier_for_team(identifier: &str, team: &str) -> String {
    if identifier.split('.').any(|part| part == team) {
        identifier.to_owned()
    } else {
        format!("{identifier}.{team}")
    }
}

/// Icon files written in the app, with their size in pixels.
const ICONS: &[(&str, u32)] = &[
    ("SideroadIcon60x60@2x.png", 120),
    ("SideroadIcon76x76@2x~ipad.png", 152),
];

/// The SDK the app claims for Liquid Glass, `xxxx.yy.zz` packed as
/// `x << 16 | y << 8 | z`: 26.0.0.
const LIQUID_GLASS_SDK: u32 = 26 << 16;

/// Offset of the SDK in an `LC_BUILD_VERSION`.
const SDK_OFFSET: usize = 16;

impl Bundle {
    /// Applies `changes` to this app and its nested apps.
    pub fn apply(&self, changes: &Changes) -> Result<(), Error> {
        if let Some(identifier) = &changes.identifier {
            let old = self.identifier()?;
            for bundle in self.nested_apps()?.iter().chain([self]) {
                bundle.replace_identifier(&old, identifier)?;
            }
        }
        if let Some(icon) = &changes.icon {
            self.set_icon(icon)?;
        }
        if changes.liquid_glass {
            set_sdk(&self.executable()?, LIQUID_GLASS_SDK)?;
        }
        self.edit_info(|info| {
            let mut set = |key: &str, value: Value| {
                info.insert(key.to_owned(), value);
            };
            if let Some(name) = &changes.name {
                set("CFBundleDisplayName", name.as_str().into());
                set("CFBundleName", name.as_str().into());
            }
            if let Some(version) = &changes.version {
                set("CFBundleShortVersionString", version.as_str().into());
                set("CFBundleVersion", version.as_str().into());
            }
            if changes.file_sharing {
                set("UIFileSharingEnabled", true.into());
                set("UISupportsDocumentBrowser", true.into());
            }
            if changes.game_mode {
                // iOS 18.6 and later; `GCSupportsGameMode` for iOS 18.0 to
                // 18.5.
                set("LSSupportsGameMode", true.into());
                set("GCSupportsGameMode", true.into());
            }
            if changes.pro_motion {
                set("CADisableMinimumFrameDurationOnPhone", true.into());
            }
            if changes.liquid_glass {
                set("UIDesignRequiresCompatibility", false.into());
            }
        })
    }

    fn set_icon(&self, icon: &std::path::Path) -> Result<(), Error> {
        let image = image::open(icon)?;
        for (file, size) in ICONS {
            let resized = image.resize_to_fill(
                *size,
                *size,
                image::imageops::FilterType::Lanczos3,
            );
            resized.save_with_format(
                self.path.join(file),
                image::ImageFormat::Png,
            )?;
        }
        let icons = |files: &[&str]| {
            let files = files.iter().map(|file| Value::from(*file)).collect();
            let primary = Dictionary::from_iter([
                ("CFBundleIconFiles".to_owned(), Value::Array(files)),
                ("CFBundleIconName".to_owned(), "SideroadIcon".into()),
            ]);
            Value::Dictionary(Dictionary::from_iter([(
                "CFBundlePrimaryIcon".to_owned(),
                Value::Dictionary(primary),
            )]))
        };
        self.edit_info(|info| {
            info.insert("CFBundleIcons".into(), icons(&["SideroadIcon60x60"]));
            info.insert(
                "CFBundleIcons~ipad".into(),
                icons(&["SideroadIcon60x60", "SideroadIcon76x76"]),
            );
        })
    }

    /// Gives `app` the signing certificate, as a PKCS#12 file, and its
    /// serial number: SideStore and AltStore sign apps with it.
    pub fn embed_certificate(
        &self,
        app: KnownApp,
        serial_number: &str,
        pkcs12: &[u8],
    ) -> Result<(), Error> {
        let bundle = match app {
            KnownApp::SideStore | KnownApp::AltStore => self.clone(),
            KnownApp::LiveContainerAndSideStore => {
                let framework = self
                    .path
                    .join("Frameworks")
                    .join(crate::apps::SIDESTORE_FRAMEWORK);
                Bundle::open(framework)?
            }
            KnownApp::LiveContainer => return Ok(()),
        };
        bundle.edit_info(|info| {
            info.insert("ALTCertificateID".into(), serial_number.into());
        })?;
        fs::write(bundle.path.join("ALTCertificate.p12"), pkcs12)?;
        Ok(())
    }
}

/// Sets the SDK of every architecture of an executable.
fn set_sdk(executable: &std::path::Path, sdk: u32) -> Result<(), Error> {
    let invalid = |e| Error::InvalidExecutable(executable.to_owned(), e);
    let mut file =
        macho::MachO::parse(&fs::read(executable)?).map_err(invalid)?;
    for slice in file.slices_mut() {
        // The commands borrow the data of the slice: their offset in it is
        // the distance between the two.
        let start = slice.data().as_ptr() as usize;
        let offsets: Vec<usize> = slice
            .load_commands()
            .iter()
            .filter(|command| command.command == macho::LC_BUILD_VERSION)
            .map(|command| command.data.as_ptr() as usize - start + SDK_OFFSET)
            .collect();
        let mut data = slice.data().to_vec();
        for offset in offsets {
            data[offset..offset + 4].copy_from_slice(&sdk.to_le_bytes());
        }
        *slice = macho::Slice::parse(data).map_err(invalid)?;
    }
    fs::write(executable, file.into_bytes().map_err(invalid)?)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{app, write_bundle};

    #[test]
    fn adds_the_team_once() {
        assert_eq!(identifier_for_team("com.a.b", "TEAM"), "com.a.b.TEAM");
        assert_eq!(identifier_for_team("com.a.b.TEAM", "TEAM"), "com.a.b.TEAM");
        assert_eq!(
            identifier_for_team("com.TEAMS.b", "TEAM"),
            "com.TEAMS.b.TEAM"
        );
    }

    #[test]
    fn applies_the_changes() {
        let dir = tempfile::tempdir().unwrap();
        let bundle = app(dir.path());
        let extension = write_bundle(
            &bundle.path.join("PlugIns"),
            "S.appex",
            &[("CFBundleIdentifier", "com.example.app.share")],
        );
        let icon = dir.path().join("icon.png");
        image::RgbImage::new(10, 20).save(&icon).unwrap();
        let changes = Changes {
            name: Some("New".into()),
            identifier: Some("org.new".into()),
            version: Some("2.0".into()),
            icon: Some(icon),
            file_sharing: true,
            game_mode: true,
            pro_motion: true,
            liquid_glass: true,
        };
        bundle.apply(&changes).unwrap();

        let info = bundle.info().unwrap();
        assert_eq!(bundle.identifier().unwrap(), "org.new");
        assert_eq!(extension.identifier().unwrap(), "org.new.share");
        assert_eq!(bundle.name().unwrap(), "New");
        assert_eq!(info["CFBundleVersion"].as_string(), Some("2.0"));
        for key in [
            "UIFileSharingEnabled",
            "LSSupportsGameMode",
            "CADisableMinimumFrameDurationOnPhone",
        ] {
            assert_eq!(info[key].as_boolean(), Some(true), "{key}");
        }
        assert_eq!(info["UIDesignRequiresCompatibility"], false.into());
        let resized = image::open(bundle.path.join(ICONS[1].0)).unwrap();
        assert_eq!((resized.width(), resized.height()), (152, 152));
        assert!(info.contains_key("CFBundleIcons~ipad"));

        let executable = fs::read(bundle.executable().unwrap()).unwrap();
        let file = macho::MachO::parse(&executable).unwrap();
        let version = file.slices()[0].build_version().unwrap().unwrap();
        assert_eq!(version.sdk, LIQUID_GLASS_SDK);
    }

    #[test]
    fn keeps_the_app_without_changes() {
        let dir = tempfile::tempdir().unwrap();
        let bundle = app(dir.path());
        let before = bundle.info().unwrap();
        bundle.apply(&Changes::default()).unwrap();
        assert_eq!(bundle.info().unwrap(), before);
    }

    #[test]
    fn reports_invalid_icons_and_executables() {
        let dir = tempfile::tempdir().unwrap();
        let bundle = app(dir.path());
        let icon = dir.path().join("icon.png");
        fs::write(&icon, "not an image").unwrap();
        let changes = Changes {
            icon: Some(icon),
            ..Changes::default()
        };
        assert!(matches!(bundle.apply(&changes), Err(Error::Icon(_))));

        fs::write(bundle.executable().unwrap(), "not a Mach-O").unwrap();
        let changes = Changes {
            liquid_glass: true,
            ..Changes::default()
        };
        assert!(matches!(
            bundle.apply(&changes),
            Err(Error::InvalidExecutable(..))
        ));
    }

    #[test]
    fn embeds_the_certificate_where_the_app_reads_it() {
        let dir = tempfile::tempdir().unwrap();
        let bundle = app(dir.path());
        bundle
            .embed_certificate(KnownApp::SideStore, "1A", b"p12")
            .unwrap();
        assert_eq!(
            fs::read(bundle.path.join("ALTCertificate.p12")).unwrap(),
            b"p12"
        );
        assert_eq!(bundle.info().unwrap()["ALTCertificateID"], "1A".into());

        let framework = write_bundle(
            &bundle.path.join("Frameworks"),
            crate::apps::SIDESTORE_FRAMEWORK,
            &[],
        );
        bundle
            .embed_certificate(KnownApp::LiveContainerAndSideStore, "2B", b"x")
            .unwrap();
        assert_eq!(framework.info().unwrap()["ALTCertificateID"], "2B".into());

        let other = app(&dir.path().join("other"));
        other
            .embed_certificate(KnownApp::LiveContainer, "3C", b"y")
            .unwrap();
        assert!(!other.path.join("ALTCertificate.p12").exists());
    }
}

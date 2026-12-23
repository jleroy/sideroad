//! Code signature of an app and of the bundles and libraries in it.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use apple_codesign_quick::{
    BundleInputs, BundleSigner, CodeSignError, RustCryptoCmsSigner,
};

use crate::{Bundle, Profile, SigningIdentity, bundle, entitlements};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("The app is invalid")]
    Bundle(#[from] bundle::Error),
    #[error("The entitlements of the app are invalid")]
    Entitlements(#[from] entitlements::Error),
    #[error("The app couldn't be signed")]
    Signature(#[from] CodeSignError),
    #[error("The signature of the app couldn't be removed")]
    Removal(#[source] std::io::Error),
}

/// How an app is signed.
pub enum Signature<'a> {
    /// With a development certificate, and the profile of each app by path
    /// in the app, empty for the app itself. Apps without one get the
    /// profile of the app. The entitlements of the `entitlements` file are
    /// added to those of each app.
    Team {
        identity: &'a SigningIdentity,
        profiles: &'a BTreeMap<PathBuf, Profile>,
        entitlements: Option<&'a Path>,
    },
    /// With an imported provisioning profile and the identity of one of its
    /// certificates: each app keeps those of its entitlements that the
    /// profile allows, with its app groups. The app embeds the profile, and
    /// the others too if its App ID covers them. The entitlements of the
    /// `entitlements` file are added to those of each app.
    Profile {
        identity: &'a SigningIdentity,
        profile: &'a Profile,
        entitlements: Option<&'a Path>,
    },
    /// Without a certificate, each executable keeping its entitlements:
    /// only Macs run such apps.
    AdHoc,
}

/// Signs `app` and everything in it, replacing their signatures.
pub fn sign(app: &Bundle, signature: &Signature<'_>) -> Result<(), Error> {
    let mut apps = Vec::new();
    for bundle in std::iter::once(app.clone()).chain(app.nested_apps()?) {
        let path = bundle
            .path
            .strip_prefix(&app.path)
            .unwrap_or(&bundle.path)
            .to_owned();
        let executable = entitlements::read(&bundle.executable()?)?;
        apps.push((path, bundle, executable));
    }
    let app_groups = match signature {
        Signature::Profile { profile, .. } => entitlements::AppGroups::new(
            &profile.entitlements,
            apps.iter().map(|(_, _, executable)| executable.as_ref()),
        ),
        _ => entitlements::AppGroups::default(),
    };

    let mut bundles = BTreeMap::new();
    for (path, bundle, executable) in apps {
        let inputs = match signature {
            Signature::AdHoc => BundleInputs {
                entitlements: executable.unwrap_or_default(),
                profile: None,
            },
            Signature::Team {
                profiles,
                entitlements: file,
                ..
            } => {
                let Some(profile) =
                    profiles.get(&path).or_else(|| profiles.get(Path::new("")))
                else {
                    continue;
                };
                let mut entitlements = entitlements::for_app(
                    &profile.entitlements,
                    &profile.team,
                    &bundle.identifier()?,
                    executable.as_ref(),
                );
                if let Some(file) = file {
                    entitlements::add_file(
                        &mut entitlements,
                        file,
                        &profile.entitlements,
                    )?;
                }
                BundleInputs {
                    entitlements,
                    profile: Some(profile.data.clone()),
                }
            }
            Signature::Profile {
                profile,
                entitlements: file,
                ..
            } => {
                let identifier = bundle.identifier()?;
                let (mut entitlements, _) = entitlements::allowed_for_app(
                    &profile.entitlements,
                    &profile.team,
                    &identifier,
                    executable.as_ref(),
                    &app_groups,
                );
                if let Some(file) = file {
                    entitlements::add_file(
                        &mut entitlements,
                        file,
                        &profile.entitlements,
                    )?;
                }
                // iOS needs the profile in the app, even when its App ID is
                // another one; an app extension it doesn't cover has none.
                let embeds =
                    path.as_os_str().is_empty() || profile.covers(&identifier);
                if !embeds {
                    // One left by an earlier signature would be another
                    // team's.
                    remove_profile(&bundle.path).map_err(Error::Removal)?;
                }
                BundleInputs {
                    entitlements,
                    profile: embeds.then(|| profile.data.clone()),
                }
            }
        };
        bundles.insert(path, inputs);
    }

    let cms;
    let identity = match signature {
        Signature::AdHoc => apple_codesign_quick::SigningIdentity::AdHoc,
        Signature::Team { identity, .. }
        | Signature::Profile { identity, .. } => {
            // Apple's intermediate and root certificates come with the
            // signer.
            cms = RustCryptoCmsSigner::from_der(
                &identity.key,
                &identity.certificate,
                std::iter::empty::<&[u8]>(),
            )?;
            apple_codesign_quick::SigningIdentity::certificate(&cms)?
        }
    };
    let mut bundle = apple_codesign_quick::Bundle::open(&app.path)?;
    BundleSigner { identity, bundles }.sign(&mut bundle)?;
    Ok(())
}

/// Removes the signature files of `app` and of everything in it: their
/// profiles and `_CodeSignature` folders. The signatures in the
/// executables stay, invalid once the app is changed: signing again
/// replaces them.
pub fn unsign(app: &Bundle) -> Result<(), Error> {
    remove_signature_files(&app.path).map_err(Error::Removal)
}

fn remove_profile(bundle: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(bundle.join("embedded.mobileprovision")) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

fn remove_signature_files(dir: &Path) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        // Links are left as they are: they could lead out of the app.
        let kind = entry.file_type()?;
        if kind.is_dir() {
            if entry.file_name() == "_CodeSignature" {
                std::fs::remove_dir_all(&path)?;
            } else {
                remove_signature_files(&path)?;
            }
        } else if kind.is_file()
            && entry.file_name() == "embedded.mobileprovision"
        {
            std::fs::remove_file(&path)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::fs;

    use plist::{Dictionary, Value};

    use super::*;
    use crate::testing::{
        ProfileFixture, app, executable, executable_with, identity, profile,
        write_bundle,
    };

    /// `Example.app` with a signed extension, `Frameworks/F.framework` and
    /// a loose library.
    fn example(dir: &Path) -> Bundle {
        let app = app(dir);
        let extension = write_bundle(
            &app.path.join("PlugIns"),
            "S.appex",
            &[
                ("CFBundleIdentifier", "com.example.app.share"),
                ("CFBundleExecutable", "S"),
            ],
        );
        let groups = Value::Array(vec!["ABCDE12345.shared".into()]);
        let entitlements = Dictionary::from_iter([(
            "keychain-access-groups".to_owned(),
            groups,
        )]);
        fs::write(extension.path.join("S"), executable_with(entitlements))
            .unwrap();
        let framework = app.path.join("Frameworks/F.framework");
        fs::create_dir_all(&framework).unwrap();
        plist::to_file_xml(
            framework.join("Info.plist"),
            &Dictionary::from_iter([
                ("CFBundleIdentifier".to_owned(), Value::from("com.f")),
                ("CFBundleExecutable".to_owned(), "F".into()),
                ("CFBundlePackageType".to_owned(), "FMWK".into()),
            ]),
        )
        .unwrap();
        fs::write(framework.join("F"), executable()).unwrap();
        app
    }

    fn read(bundle: &Path, executable: &str) -> Option<Dictionary> {
        entitlements::read(&bundle.join(executable)).unwrap()
    }

    #[test]
    fn signs_with_a_certificate_and_the_profiles() {
        let dir = tempfile::tempdir().unwrap();
        let app = example(dir.path());
        let identity = identity();
        let profile = |id| Profile::parse(profile("TEAM000001", id)).unwrap();
        let profiles = BTreeMap::from([
            (PathBuf::new(), profile("com.example.app")),
            (
                PathBuf::from("PlugIns/S.appex"),
                profile("com.example.app.share"),
            ),
        ]);
        let file = dir.path().join("custom.plist");
        plist::to_file_xml(
            &file,
            &Dictionary::from_iter([(
                "get-task-allow".to_owned(),
                Value::from(false),
            )]),
        )
        .unwrap();
        let signature = Signature::Team {
            identity: &identity,
            profiles: &profiles,
            entitlements: Some(&file),
        };
        sign(&app, &signature).unwrap();

        let entitlements = read(&app.path, "Example").unwrap();
        assert_eq!(entitlements["get-task-allow"], Value::from(false));
        assert!(app.path.join("embedded.mobileprovision").exists());
        let extension = app.path.join("PlugIns/S.appex");
        let entitlements = read(&extension, "S").unwrap();
        assert_eq!(
            entitlements["application-identifier"],
            Value::from("TEAM000001.com.example.app.share")
        );
        assert_eq!(
            entitlements["keychain-access-groups"],
            Value::Array(vec!["TEAM000001.shared".into()])
        );
        let framework = app.path.join("Frameworks/F.framework");
        assert_eq!(read(&framework, "F"), Some(Dictionary::new()));
        assert!(framework.join("_CodeSignature/CodeResources").exists());
    }

    #[test]
    fn gives_the_profile_of_the_app_to_the_others() {
        let dir = tempfile::tempdir().unwrap();
        let app = example(dir.path());
        let identity = identity();
        let profile = profile("TEAM000001", "com.example.app");
        let profiles = BTreeMap::from([(
            PathBuf::new(),
            Profile::parse(profile).unwrap(),
        )]);
        let signature = Signature::Team {
            identity: &identity,
            profiles: &profiles,
            entitlements: None,
        };
        sign(&app, &signature).unwrap();
        let extension = app.path.join("PlugIns/S.appex");
        assert!(extension.join("embedded.mobileprovision").exists());

        // Without any profile, nothing gets entitlements.
        let empty = BTreeMap::new();
        let signature = Signature::Team {
            identity: &identity,
            profiles: &empty,
            entitlements: None,
        };
        sign(&app, &signature).unwrap();
    }

    #[test]
    fn refuses_entitlements_that_the_profile_does_not_allow() {
        let dir = tempfile::tempdir().unwrap();
        let app = example(dir.path());
        let identity = identity();
        let profile = profile("TEAM000001", "com.example.app");
        let profiles = BTreeMap::from([(
            PathBuf::new(),
            Profile::parse(profile).unwrap(),
        )]);
        let file = dir.path().join("custom.plist");
        plist::to_file_xml(
            &file,
            &Dictionary::from_iter([(
                "com.apple.private".to_owned(),
                Value::from(true),
            )]),
        )
        .unwrap();
        let signature = Signature::Team {
            identity: &identity,
            profiles: &profiles,
            entitlements: Some(&file),
        };
        assert!(matches!(
            sign(&app, &signature),
            Err(Error::Entitlements(entitlements::Error::NotAllowed(_)))
        ));
    }

    #[test]
    fn refuses_a_key_that_is_not_the_certificate_one() {
        let dir = tempfile::tempdir().unwrap();
        let app = example(dir.path());
        let mut identity = identity();
        identity.key = identity.key[..10].to_vec();
        let profiles = BTreeMap::new();
        let signature = Signature::Team {
            identity: &identity,
            profiles: &profiles,
            entitlements: None,
        };
        assert!(matches!(sign(&app, &signature), Err(Error::Signature(_))));
    }

    #[test]
    fn signs_with_an_imported_profile() {
        let dir = tempfile::tempdir().unwrap();
        let app = example(dir.path());
        let identity = identity();
        let extension = app.path.join("PlugIns/S.appex");
        fs::write(extension.join("embedded.mobileprovision"), b"old").unwrap();
        let mut fixture = ProfileFixture::new("TEAM000001", "com.profile");
        fixture.entitlements.insert(
            "keychain-access-groups".to_owned(),
            Value::Array(vec!["TEAM000001.*".into()]),
        );
        let profile = Profile::parse(fixture.build()).unwrap();
        let signature = Signature::Profile {
            identity: &identity,
            profile: &profile,
            entitlements: None,
        };
        sign(&app, &signature).unwrap();

        // The app keeps its identifier, with the App ID of the profile.
        let entitlements = read(&app.path, "Example").unwrap();
        assert_eq!(
            entitlements["application-identifier"],
            Value::from("TEAM000001.com.profile")
        );
        assert!(app.path.join("embedded.mobileprovision").exists());
        let entitlements = read(&extension, "S").unwrap();
        assert_eq!(
            entitlements["keychain-access-groups"],
            Value::Array(vec!["TEAM000001.shared".into()])
        );
        assert!(!extension.join("embedded.mobileprovision").exists());

        // A wildcard App ID covers the extension, which gets its own.
        let profile =
            Profile::parse(crate::testing::profile("TEAM000001", "*")).unwrap();
        let file = dir.path().join("custom.plist");
        plist::to_file_xml(
            &file,
            &Dictionary::from_iter([(
                "get-task-allow".to_owned(),
                Value::from(false),
            )]),
        )
        .unwrap();
        let signature = Signature::Profile {
            identity: &identity,
            profile: &profile,
            entitlements: Some(&file),
        };
        sign(&app, &signature).unwrap();
        let entitlements = read(&extension, "S").unwrap();
        assert_eq!(
            entitlements["application-identifier"],
            Value::from("TEAM000001.com.example.app.share")
        );
        assert_eq!(entitlements["get-task-allow"], Value::from(false));
        assert!(!entitlements.contains_key("keychain-access-groups"));
        assert!(extension.join("embedded.mobileprovision").exists());

        // The extension's profile can't be removed from a file.
        fs::remove_file(extension.join("embedded.mobileprovision")).unwrap();
        fs::create_dir(extension.join("embedded.mobileprovision")).unwrap();
        let profile =
            Profile::parse(crate::testing::profile("TEAM000001", "com.p"))
                .unwrap();
        let signature = Signature::Profile {
            identity: &identity,
            profile: &profile,
            entitlements: None,
        };
        assert!(matches!(sign(&app, &signature), Err(Error::Removal(_))));
    }

    #[test]
    fn signs_ad_hoc_keeping_the_entitlements() {
        let dir = tempfile::tempdir().unwrap();
        let app = example(dir.path());
        sign(&app, &Signature::AdHoc).unwrap();
        let extension = app.path.join("PlugIns/S.appex");
        let entitlements = read(&extension, "S").unwrap();
        assert!(entitlements.contains_key("keychain-access-groups"));
        assert!(!app.path.join("embedded.mobileprovision").exists());
    }

    #[test]
    fn removes_the_signature_files() {
        let dir = tempfile::tempdir().unwrap();
        let app = example(dir.path());
        sign(&app, &Signature::AdHoc).unwrap();
        let extension = app.path.join("PlugIns/S.appex");
        for bundle in [&app.path, &extension] {
            fs::write(bundle.join("embedded.mobileprovision"), b"").unwrap();
        }
        let framework = app.path.join("Frameworks/F.framework");
        assert!(framework.join("_CodeSignature").exists());
        unsign(&app).unwrap();
        for bundle in [&app.path, &extension, &framework] {
            assert!(!bundle.join("_CodeSignature").exists());
            assert!(!bundle.join("embedded.mobileprovision").exists());
        }
        assert!(app.path.join("Example").exists());
        fs::remove_dir_all(&app.path).unwrap();
        assert!(matches!(unsign(&app), Err(Error::Removal(_))));
    }

    #[test]
    fn reports_invalid_apps() {
        let dir = tempfile::tempdir().unwrap();
        let app = app(dir.path());
        fs::write(app.path.join("Example"), b"not an executable").unwrap();
        assert!(matches!(
            sign(&app, &Signature::AdHoc),
            Err(Error::Entitlements(_))
        ));
        fs::remove_file(app.path.join("Example")).unwrap();
        assert!(sign(&app, &Signature::AdHoc).is_err());
    }
}

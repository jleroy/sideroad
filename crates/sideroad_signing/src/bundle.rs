//! Bundles of an app extracted from its package: the app and the apps and
//! extensions nested in it, with their Info.plist.

mod changes;

use std::fs;
use std::path::{Path, PathBuf};

use plist::{Dictionary, Value};

pub use changes::{Changes, identifier_for_team};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("The app couldn't be read or written")]
    Io(#[from] std::io::Error),
    #[error("{0} is not an app, an app extension or a framework")]
    NotABundle(PathBuf),
    #[error("The Info.plist of {path} is invalid")]
    InvalidInfo { path: PathBuf, source: plist::Error },
    #[error("The Info.plist of {path} has no {key}")]
    MissingKey { path: PathBuf, key: &'static str },
    #[error("The executable of {0} is invalid")]
    InvalidExecutable(PathBuf, #[source] macho::Error),
    #[error("The icon couldn't be converted")]
    Icon(#[from] image::ImageError),
}

/// What a bundle is, from its extension.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BundleKind {
    /// `.app`, the main app or an embedded one such as a Watch app.
    App,
    /// `.appex`.
    AppExtension,
    /// `.framework`.
    Framework,
}

impl BundleKind {
    fn of(path: &Path) -> Option<Self> {
        match path.extension()?.to_str()? {
            "app" => Some(Self::App),
            "appex" => Some(Self::AppExtension),
            "framework" => Some(Self::Framework),
            _ => None,
        }
    }

    /// Whether it has entitlements, an App ID and a profile.
    pub fn is_app(self) -> bool {
        matches!(self, Self::App | Self::AppExtension)
    }
}

/// A bundle on disk. Its Info.plist is read on each access, so that changes
/// made through another `Bundle` are seen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bundle {
    pub path: PathBuf,
    pub kind: BundleKind,
}

/// Deepest nesting followed: real apps nest about four deep, and a crafted
/// package could otherwise recurse endlessly.
const MAX_DEPTH: usize = 16;

/// Keys that name the bundle identifier of a related app, which follow its
/// changes.
const RELATED_IDENTIFIERS: &[&[&str]] = &[
    &["CFBundleIdentifier"],
    &["WKCompanionAppBundleIdentifier"],
    &[
        "NSExtension",
        "NSExtensionAttributes",
        "WKAppBundleIdentifier",
    ],
];

impl Bundle {
    pub fn open(path: impl Into<PathBuf>) -> Result<Self, Error> {
        let path = path.into();
        let kind = BundleKind::of(&path)
            .filter(|_| path.join("Info.plist").is_file())
            .ok_or_else(|| Error::NotABundle(path.clone()))?;
        Ok(Self { path, kind })
    }

    pub fn info(&self) -> Result<Dictionary, Error> {
        plist::from_file(self.path.join("Info.plist")).map_err(|source| {
            Error::InvalidInfo {
                path: self.path.clone(),
                source,
            }
        })
    }

    /// Changes the Info.plist with `edit`.
    pub fn edit_info(
        &self,
        edit: impl FnOnce(&mut Dictionary),
    ) -> Result<(), Error> {
        let mut info = self.info()?;
        edit(&mut info);
        Value::Dictionary(info)
            .to_file_xml(self.path.join("Info.plist"))
            .map_err(|source| Error::InvalidInfo {
                path: self.path.clone(),
                source,
            })
    }

    fn string(&self, key: &'static str) -> Result<String, Error> {
        self.info()?
            .get(key)
            .and_then(Value::as_string)
            .map(str::to_owned)
            .ok_or_else(|| Error::MissingKey {
                path: self.path.clone(),
                key,
            })
    }

    pub fn identifier(&self) -> Result<String, Error> {
        self.string("CFBundleIdentifier")
    }

    /// The name to show: the display name, or else the bundle name, or else
    /// the executable.
    pub fn name(&self) -> Result<String, Error> {
        let info = self.info()?;
        ["CFBundleDisplayName", "CFBundleName", "CFBundleExecutable"]
            .iter()
            .find_map(|key| info.get(*key)?.as_string())
            .map(str::to_owned)
            .ok_or_else(|| Error::MissingKey {
                path: self.path.clone(),
                key: "CFBundleName",
            })
    }

    /// The path of the executable, which may not exist.
    pub fn executable(&self) -> Result<PathBuf, Error> {
        let name = self.string("CFBundleExecutable")?;
        // A crafted package could point outside the bundle.
        if Path::new(&name).components().count() != 1 || name == ".." {
            return Err(Error::MissingKey {
                path: self.path.clone(),
                key: "CFBundleExecutable",
            });
        }
        Ok(self.path.join(name))
    }

    /// The apps and app extensions nested in this bundle, at any depth, the
    /// deepest first.
    pub fn nested_apps(&self) -> Result<Vec<Bundle>, Error> {
        let mut bundles = Vec::new();
        collect(&self.path, 0, &mut bundles)?;
        bundles.sort_by_key(|bundle| {
            std::cmp::Reverse(bundle.path.components().count())
        });
        Ok(bundles)
    }

    /// Replaces `old` with `new` in the bundle identifiers of the
    /// Info.plist: its own and those of the related apps.
    pub fn replace_identifier(
        &self,
        old: &str,
        new: &str,
    ) -> Result<(), Error> {
        self.edit_info(|info| {
            for keys in RELATED_IDENTIFIERS {
                if let Some(Value::String(value)) = value_at(info, keys) {
                    *value = value.replace(old, new);
                }
            }
        })
    }
}

fn value_at<'d>(
    dictionary: &'d mut Dictionary,
    keys: &[&str],
) -> Option<&'d mut Value> {
    let (last, parents) = keys.split_last()?;
    let mut dictionary = dictionary;
    for key in parents {
        dictionary = dictionary.get_mut(*key)?.as_dictionary_mut()?;
    }
    dictionary.get_mut(*last)
}

fn collect(
    dir: &Path,
    depth: usize,
    bundles: &mut Vec<Bundle>,
) -> Result<(), Error> {
    if depth > MAX_DEPTH {
        return Ok(());
    }
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        if !entry.file_type()?.is_dir() {
            continue;
        }
        let path = entry.path();
        if let Ok(bundle) = Bundle::open(&path)
            && bundle.kind.is_app()
        {
            bundles.push(bundle);
        }
        collect(&path, depth + 1, bundles)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{app, write_bundle};

    #[test]
    fn opens_bundles_and_reads_their_info() {
        let dir = tempfile::tempdir().unwrap();
        let bundle = app(dir.path());
        assert_eq!(bundle.kind, BundleKind::App);
        assert_eq!(bundle.identifier().unwrap(), "com.example.app");
        assert_eq!(bundle.name().unwrap(), "Example");
        assert_eq!(bundle.executable().unwrap(), bundle.path.join("Example"));

        let missing = Bundle::open(dir.path().join("Missing.app"));
        assert!(matches!(missing, Err(Error::NotABundle(_))));
        let other = dir.path().join("Other.bundle");
        fs::create_dir(&other).unwrap();
        fs::write(other.join("Info.plist"), "").unwrap();
        assert!(matches!(Bundle::open(&other), Err(Error::NotABundle(_))));
    }

    #[test]
    fn falls_back_on_other_names() {
        let dir = tempfile::tempdir().unwrap();
        let bundle =
            write_bundle(dir.path(), "A.app", &[("CFBundleExecutable", "A")]);
        assert_eq!(bundle.name().unwrap(), "A");
        assert!(matches!(
            bundle.identifier(),
            Err(Error::MissingKey {
                key: "CFBundleIdentifier",
                ..
            })
        ));
        let nameless = write_bundle(dir.path(), "B.app", &[]);
        assert!(matches!(nameless.name(), Err(Error::MissingKey { .. })));
    }

    #[test]
    fn refuses_executables_outside_the_bundle() {
        let dir = tempfile::tempdir().unwrap();
        for (index, name) in ["../x", "/bin/sh", "a/b", ".."].iter().enumerate()
        {
            let bundle = write_bundle(
                dir.path(),
                &format!("{index}.app"),
                &[("CFBundleExecutable", name)],
            );
            assert!(bundle.executable().is_err(), "{name}");
        }
    }

    #[test]
    fn reports_invalid_info() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("A.app");
        fs::create_dir(&path).unwrap();
        fs::write(path.join("Info.plist"), "not a plist").unwrap();
        let bundle = Bundle::open(&path).unwrap();
        assert!(matches!(bundle.info(), Err(Error::InvalidInfo { .. })));
        assert!(matches!(
            bundle.edit_info(|_| {}),
            Err(Error::InvalidInfo { .. })
        ));
    }

    #[test]
    fn finds_the_nested_apps_deepest_first() {
        let dir = tempfile::tempdir().unwrap();
        let root = app(dir.path());
        let plugins = root.path.join("PlugIns");
        let watch = root.path.join("Watch");
        write_bundle(&plugins, "Share.appex", &[]);
        let watch_app = write_bundle(&watch, "Watch.app", &[]);
        write_bundle(&watch_app.path.join("PlugIns"), "W.appex", &[]);
        write_bundle(&root.path.join("Frameworks"), "F.framework", &[]);
        fs::create_dir_all(root.path.join("Empty.appex")).unwrap();

        let names: Vec<_> = root
            .nested_apps()
            .unwrap()
            .iter()
            .map(|b| b.path.strip_prefix(&root.path).unwrap().to_owned())
            .collect();
        assert_eq!(names[0], Path::new("Watch/Watch.app/PlugIns/W.appex"));
        assert_eq!(names.len(), 3);
        assert!(names.contains(&PathBuf::from("PlugIns/Share.appex")));
        assert!(names.contains(&PathBuf::from("Watch/Watch.app")));
    }

    #[test]
    fn stops_at_the_maximum_depth() {
        let dir = tempfile::tempdir().unwrap();
        let mut path = dir.path().to_owned();
        for _ in 0..=MAX_DEPTH + 1 {
            path.push("d");
        }
        write_bundle(&path, "Deep.appex", &[]);
        let root = Bundle {
            path: dir.path().to_owned(),
            kind: BundleKind::App,
        };
        assert!(root.nested_apps().unwrap().is_empty());
    }

    #[test]
    fn replaces_the_identifiers_of_related_apps() {
        let dir = tempfile::tempdir().unwrap();
        let bundle = app(dir.path());
        bundle
            .edit_info(|info| {
                let attributes = Dictionary::from_iter([(
                    "WKAppBundleIdentifier".to_owned(),
                    Value::from("com.example.app.watch"),
                )]);
                let extension = Dictionary::from_iter([(
                    "NSExtensionAttributes".to_owned(),
                    Value::Dictionary(attributes),
                )]);
                info.insert("NSExtension".into(), extension.into());
                info.insert("WKCompanionAppBundleIdentifier".into(), 1.into());
            })
            .unwrap();
        bundle
            .replace_identifier("com.example.app", "com.example.app.TEAM")
            .unwrap();
        let mut info = bundle.info().unwrap();
        assert_eq!(bundle.identifier().unwrap(), "com.example.app.TEAM");
        let watch = value_at(&mut info, RELATED_IDENTIFIERS[2]).unwrap();
        assert_eq!(watch.as_string(), Some("com.example.app.TEAM.watch"));
        assert_eq!(info["WKCompanionAppBundleIdentifier"], 1.into());
    }
}

//! Packages: `.ipa` files, zip archives holding an app in `Payload/`.

mod cgbi;

use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

use plist::{Dictionary, Value};
use zip::ZipArchive;
use zip::write::SimpleFileOptions;

use crate::{Bundle, KnownApp, bundle};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("The package couldn't be read or written")]
    Io(#[from] std::io::Error),
    #[error("The package is not a valid archive")]
    Zip(#[from] zip::result::ZipError),
    #[error("The package has no app")]
    MissingApp,
    #[error("The Info.plist of the app is invalid")]
    InvalidInfo(#[from] plist::Error),
    #[error("The extracted app is invalid")]
    Bundle(#[from] bundle::Error),
    #[error("The entitlements of the app couldn't be read")]
    Entitlements(#[source] apple_codesign_quick::CodeSignError),
}

/// What a package shows before it is extracted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackageInfo {
    pub name: String,
    /// Name of the app's folder, such as `MyApp.app`.
    pub file_name: String,
    pub identifier: String,
    pub version: String,
    /// The icon of the app, as a standard PNG.
    pub icon: Option<Vec<u8>>,
    /// Apps and app extensions nested in the app: each needs an App ID
    /// when it is registered.
    pub extension_count: usize,
    pub app: Option<KnownApp>,
}

/// An opened package.
#[derive(Clone, Debug)]
pub struct Package {
    pub path: PathBuf,
    pub info: PackageInfo,
}

impl Package {
    pub fn open(path: impl Into<PathBuf>) -> Result<Self, Error> {
        let path = path.into();
        let mut archive = ZipArchive::new(File::open(&path)?)?;
        let entries: Vec<String> =
            archive.file_names().map(str::to_owned).collect();
        let app_dir = app_dir(&entries)?;
        let info: Dictionary = plist::from_bytes(&read(
            &mut archive,
            &format!("{app_dir}/Info.plist"),
        )?)?;
        let string = |key: &str| info.get(key).and_then(Value::as_string);
        let identifier = string("CFBundleIdentifier").unwrap_or_default();
        let embeds_sidestore = entries
            .iter()
            .any(|entry| entry.contains(crate::apps::SIDESTORE_FRAMEWORK));
        let info = PackageInfo {
            name: ["CFBundleDisplayName", "CFBundleName", "CFBundleExecutable"]
                .into_iter()
                .find_map(string)
                .unwrap_or_default()
                .to_owned(),
            file_name: app_dir.trim_start_matches("Payload/").to_owned(),
            identifier: identifier.to_owned(),
            version: string("CFBundleShortVersionString")
                .unwrap_or_default()
                .to_owned(),
            icon: icon(&mut archive, &app_dir, &info),
            extension_count: nested_dirs(&entries, &app_dir).count(),
            app: KnownApp::detect(identifier, embeds_sidestore),
        };
        Ok(Self { path, info })
    }

    /// The entitlements of the executables of the app and of the apps and
    /// app extensions in it, the app first, read without extracting it.
    pub fn entitlements(&self) -> Result<Vec<Option<Dictionary>>, Error> {
        let mut archive = ZipArchive::new(File::open(&self.path)?)?;
        let entries: Vec<String> =
            archive.file_names().map(str::to_owned).collect();
        let app_dir = app_dir(&entries)?;
        let dirs = std::iter::once(app_dir.as_str())
            .chain(nested_dirs(&entries, &app_dir))
            .map(str::to_owned)
            .collect::<Vec<_>>();
        let mut result = Vec::new();
        for dir in dirs {
            let info: Dictionary = plist::from_bytes(&read(
                &mut archive,
                &format!("{dir}/Info.plist"),
            )?)?;
            let Some(executable) =
                info.get("CFBundleExecutable").and_then(Value::as_string)
            else {
                result.push(None);
                continue;
            };
            let name = format!("{dir}/{executable}");
            let data = read(&mut archive, &name)?;
            let entitlements =
                apple_codesign_quick::macho::parse_macho_entitlements(
                    Path::new(&name),
                    &data,
                )
                .map_err(Error::Entitlements)?;
            result.push(entitlements);
        }
        Ok(result)
    }

    /// Extracts the package in `dir`, and returns its app.
    pub fn extract(&self, dir: &Path) -> Result<Bundle, Error> {
        ZipArchive::new(File::open(&self.path)?)?.extract(dir)?;
        let app = fs::read_dir(dir.join("Payload"))?
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .find(|path| path.extension().is_some_and(|e| e == "app"))
            .ok_or(Error::MissingApp)?;
        Ok(Bundle::open(app)?)
    }
}

/// How the files of a package are stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Compression {
    /// Smaller, for packages to keep or share.
    Deflated,
    /// Faster to write and to read, for packages sent to a device.
    Stored,
}

/// Writes `app` as a package at `path`.
pub fn archive(
    app: &Bundle,
    path: &Path,
    compression: Compression,
) -> Result<(), Error> {
    let mut zip = zip::ZipWriter::new(File::create(path)?);
    let method = match compression {
        Compression::Deflated => zip::CompressionMethod::Deflated,
        Compression::Stored => zip::CompressionMethod::Stored,
    };
    let options = SimpleFileOptions::default()
        .compression_method(method)
        .unix_permissions(0o755);
    let parent = app.path.parent().ok_or(Error::MissingApp)?;
    let name = app
        .path
        .strip_prefix(parent)
        .map_err(|_| Error::MissingApp)?;
    add(
        &mut zip,
        &app.path,
        &Path::new("Payload").join(name),
        options,
    )?;
    zip.finish()?;
    Ok(())
}

fn add(
    zip: &mut zip::ZipWriter<File>,
    path: &Path,
    name: &Path,
    options: SimpleFileOptions,
) -> Result<(), Error> {
    let entry = name.to_string_lossy().replace('\\', "/");
    let kind = fs::symlink_metadata(path)?.file_type();
    if kind.is_symlink() {
        let target = fs::read_link(path)?;
        zip.add_symlink(entry, target.to_string_lossy(), options)?;
    } else if kind.is_dir() {
        zip.add_directory(entry, options)?;
        let mut children: Vec<_> =
            fs::read_dir(path)?.collect::<Result<_, _>>()?;
        children.sort_by_key(|child| child.file_name());
        for child in children {
            add(zip, &child.path(), &name.join(child.file_name()), options)?;
        }
    } else {
        zip.start_file(entry, options)?;
        std::io::copy(&mut File::open(path)?, zip)?;
    }
    Ok(())
}

/// The folder of the app: `Payload/Name.app`, with an `Info.plist`.
fn app_dir(entries: &[String]) -> Result<String, Error> {
    entries
        .iter()
        .filter_map(|entry| entry.strip_suffix("/Info.plist"))
        .find(|dir| {
            dir.ends_with(".app")
                && dir
                    .strip_prefix("Payload/")
                    .is_some_and(|name| !name.contains('/'))
        })
        .map(str::to_owned)
        .ok_or(Error::MissingApp)
}

/// The folders of the apps and app extensions in the app at `app_dir`.
fn nested_dirs<'e>(
    entries: &'e [String],
    app_dir: &'e str,
) -> impl Iterator<Item = &'e str> {
    entries
        .iter()
        .filter_map(|entry| entry.strip_suffix("/Info.plist"))
        .filter(move |dir| {
            dir.len() > app_dir.len()
                && dir.starts_with(app_dir)
                && (dir.ends_with(".app") || dir.ends_with(".appex"))
        })
}

fn read(archive: &mut ZipArchive<File>, name: &str) -> Result<Vec<u8>, Error> {
    let mut data = Vec::new();
    archive.by_name(name)?.read_to_end(&mut data)?;
    Ok(data)
}

/// The icon of the app: the first file named in its Info.plist that exists,
/// the largest first.
fn icon(
    archive: &mut ZipArchive<File>,
    app_dir: &str,
    info: &Dictionary,
) -> Option<Vec<u8>> {
    let files = |icons: Option<&Value>| -> Vec<String> {
        icons
            .and_then(Value::as_dictionary)
            .and_then(|icons| icons.get("CFBundlePrimaryIcon"))
            .and_then(Value::as_dictionary)
            .and_then(|primary| primary.get("CFBundleIconFiles"))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_string)
            .map(str::to_owned)
            .collect()
    };
    let mut names = files(info.get("CFBundleIcons"));
    names.extend(files(info.get("CFBundleIcons~ipad")));
    let top_level = info.get("CFBundleIconFiles").and_then(Value::as_array);
    names.extend(
        top_level
            .into_iter()
            .flatten()
            .filter_map(Value::as_string)
            .map(str::to_owned),
    );
    names.iter().find_map(|name| {
        ["@3x.png", "@2x.png", "@1x.png", ".png"]
            .iter()
            .find_map(|suffix| {
                read(archive, &format!("{app_dir}/{name}{suffix}"))
                    .ok()
                    .filter(|data| !data.is_empty())
            })
            .map(cgbi::normalize)
    })
}

/// Writes an archive in tests, from names and contents.
#[cfg(test)]
pub(crate) fn write_zip(path: &Path, files: &[(&str, &[u8])]) {
    use std::io::Write;
    let mut zip = zip::ZipWriter::new(File::create(path).unwrap());
    for (name, data) in files {
        zip.start_file(*name, SimpleFileOptions::default()).unwrap();
        zip.write_all(data).unwrap();
    }
    zip.finish().unwrap();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(pairs: &[(&str, Value)]) -> Vec<u8> {
        let info: Dictionary = pairs
            .iter()
            .map(|(key, value)| ((*key).to_owned(), value.clone()))
            .collect();
        let mut data = Vec::new();
        Value::Dictionary(info).to_writer_xml(&mut data).unwrap();
        data
    }

    fn icons(files: &[&str]) -> Value {
        let files = files.iter().map(|f| Value::from(*f)).collect();
        let primary = Dictionary::from_iter([(
            "CFBundleIconFiles".to_owned(),
            Value::Array(files),
        )]);
        Value::Dictionary(Dictionary::from_iter([(
            "CFBundlePrimaryIcon".to_owned(),
            Value::Dictionary(primary),
        )]))
    }

    #[test]
    fn reads_the_information_of_the_app() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.ipa");
        let main = info(&[
            ("CFBundleIdentifier", "com.SideStore.SideStore".into()),
            ("CFBundleName", "SideStore".into()),
            ("CFBundleShortVersionString", "1.0".into()),
            ("CFBundleIcons", icons(&["Missing", "AppIcon60x60"])),
        ]);
        let icon = cgbi::tests::cgbi([0, 0], 6);
        write_zip(
            &path,
            &[
                ("Payload/S.app/Info.plist", &main),
                ("Payload/S.app/AppIcon60x60@2x.png", &icon),
                ("Payload/S.app/PlugIns/W.appex/Info.plist", b""),
                ("Payload/S.app/Watch/W.app/Info.plist", b""),
                ("Payload/S.app/Frameworks/F.framework/Info.plist", b""),
            ],
        );
        let package = Package::open(&path).unwrap();
        assert_eq!(package.info.name, "SideStore");
        assert_eq!(package.info.file_name, "S.app");
        assert_eq!(package.info.version, "1.0");
        assert_eq!(package.info.extension_count, 2);
        assert_eq!(package.info.app, Some(KnownApp::SideStore));
        let icon = package.info.icon.unwrap();
        assert!(image::load_from_memory(&icon).is_ok());
    }

    #[test]
    fn finds_icons_in_every_place() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.ipa");
        let main = info(&[
            ("CFBundleIcons~ipad", icons(&["Pad"])),
            ("CFBundleIconFiles", Value::Array(vec!["Old".into()])),
        ]);
        write_zip(
            &path,
            &[
                ("Payload/A.app/Info.plist", &main),
                ("Payload/A.app/Pad.png", b""),
                ("Payload/A.app/Old.png", b"old"),
                ("Payload/A.app/Frameworks/SideStoreApp.framework/x", b""),
            ],
        );
        let package = Package::open(&path).unwrap();
        assert_eq!(package.info.icon.as_deref(), Some(&b"old"[..]));
        assert_eq!(package.info.name, "");
        assert_eq!(package.info.app, Some(KnownApp::LiveContainerAndSideStore));
    }

    #[test]
    fn refuses_packages_without_an_app() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.ipa");
        write_zip(&path, &[("Payload/x/A.app/Info.plist", b"")]);
        assert!(matches!(Package::open(&path), Err(Error::MissingApp)));
        fs::write(&path, "not a zip").unwrap();
        assert!(matches!(Package::open(&path), Err(Error::Zip(_))));
        write_zip(&path, &[("Payload/A.app/Info.plist", b"bad")]);
        assert!(matches!(Package::open(&path), Err(Error::InvalidInfo(_))));
    }

    #[test]
    fn reads_the_entitlements_without_extracting() {
        use crate::testing::{executable, executable_with};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.ipa");
        let main = info(&[("CFBundleExecutable", "A".into())]);
        let share = info(&[("CFBundleExecutable", "S".into())]);
        let other = info(&[]);
        let entitlements = Dictionary::from_iter([(
            "get-task-allow".to_owned(),
            Value::from(true),
        )]);
        let signed = executable_with(entitlements.clone());
        let unsigned = executable();
        write_zip(
            &path,
            &[
                ("Payload/A.app/Info.plist", &main),
                ("Payload/A.app/A", &signed),
                ("Payload/A.app/PlugIns/S.appex/Info.plist", &share),
                ("Payload/A.app/PlugIns/S.appex/S", &unsigned),
                ("Payload/A.app/PlugIns/O.appex/Info.plist", &other),
            ],
        );
        let package = Package::open(&path).unwrap();
        assert_eq!(
            package.entitlements().unwrap(),
            [Some(entitlements), None, None]
        );

        write_zip(
            &path,
            &[
                ("Payload/A.app/Info.plist", &main),
                ("Payload/A.app/A", b"not a Mach-O"),
            ],
        );
        assert!(matches!(
            package.entitlements(),
            Err(Error::Entitlements(_))
        ));
    }

    #[test]
    fn extracts_and_archives_the_app() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.ipa");
        let main = info(&[("CFBundleIdentifier", "com.example.app".into())]);
        write_zip(
            &path,
            &[
                ("Payload/A.app/Info.plist", &main),
                ("Payload/A.app/Frameworks/data", b"data"),
            ],
        );
        let package = Package::open(&path).unwrap();
        let app = package.extract(&dir.path().join("x")).unwrap();
        assert_eq!(app.identifier().unwrap(), "com.example.app");
        std::os::unix::fs::symlink("data", app.path.join("Frameworks/link"))
            .unwrap();

        for (name, compression) in
            [("d", Compression::Deflated), ("s", Compression::Stored)]
        {
            let output = dir.path().join(format!("{name}.ipa"));
            archive(&app, &output, compression).unwrap();
            let again = Package::open(&output).unwrap();
            let app = again.extract(&dir.path().join(name)).unwrap();
            let link = app.path.join("Frameworks/link");
            assert_eq!(fs::read_link(&link).unwrap(), Path::new("data"));
            assert_eq!(fs::read(link).unwrap(), b"data");
            let method = ZipArchive::new(File::open(&output).unwrap())
                .unwrap()
                .by_name("Payload/A.app/Frameworks/data")
                .unwrap()
                .compression();
            assert_eq!(
                method == zip::CompressionMethod::Stored,
                compression == Compression::Stored
            );
        }
    }

    #[test]
    fn reports_packages_extracted_without_an_app() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.ipa");
        let main = info(&[]);
        write_zip(&path, &[("Payload/A.app/Info.plist", &main)]);
        let package = Package::open(&path).unwrap();
        write_zip(&path, &[("Payload/readme", b"")]);
        let error = package.extract(&dir.path().join("x"));
        assert!(matches!(error, Err(Error::MissingApp)));
    }
}

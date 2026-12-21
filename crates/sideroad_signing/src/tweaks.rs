//! Tweaks: libraries, frameworks, bundles and app extensions added to an
//! app, alone or in a Debian package (`.deb`). The app loads them at launch
//! through ElleKit, which replaces Cydia Substrate.

mod deb;

use std::fs;
use std::path::{Path, PathBuf};

use macho::{Dependency, DependencyKind, LoadCommandEdits};

use crate::{Bundle, bundle};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("The tweak couldn't be read or copied")]
    Io(#[from] std::io::Error),
    #[error("{0} is not a tweak Sideroad can add")]
    Unsupported(PathBuf),
    #[error("The Debian package {0} is invalid")]
    InvalidPackage(PathBuf, #[source] std::io::Error),
    #[error("The executable {0} couldn't be changed")]
    Executable(PathBuf, #[source] macho::Error),
    #[error("The app is invalid")]
    Bundle(#[from] bundle::Error),
}

/// ElleKit, packaged as Cydia Substrate so that tweaks find it.
const ELLEKIT: &[u8] = include_bytes!("tweaks/ellekit.deb");

/// Where tweaks link Cydia Substrate, on jailbroken devices.
const SUBSTRATE: &str =
    "/Library/Frameworks/CydiaSubstrate.framework/CydiaSubstrate";
const BUNDLED_SUBSTRATE: &str =
    "@rpath/CydiaSubstrate.framework/CydiaSubstrate";

/// Adds `tweaks` to `app`, with ElleKit. Does nothing without tweaks.
pub fn inject(app: &Bundle, tweaks: &[PathBuf]) -> Result<(), Error> {
    if tweaks.is_empty() {
        return Ok(());
    }
    let work = tempfile::tempdir()?;
    let ellekit = work.path().join("ellekit.deb");
    fs::write(&ellekit, ELLEKIT)?;
    let injector = Injector {
        app,
        frameworks: app.path.join("Frameworks"),
    };
    for tweak in std::iter::once(&ellekit).chain(tweaks) {
        injector.add(tweak, work.path())?;
    }
    Ok(())
}

struct Injector<'a> {
    app: &'a Bundle,
    frameworks: PathBuf,
}

impl Injector<'_> {
    fn add(&self, tweak: &Path, work: &Path) -> Result<(), Error> {
        let kind = tweak.extension().and_then(|e| e.to_str());
        match kind {
            Some("deb") => {
                let contents = deb::extract(tweak, work)?;
                self.add_contents(&contents)
            }
            Some("dylib") if tweak.is_file() => self.add_library(tweak),
            Some("framework" | "bundle" | "appex") if tweak.is_dir() => {
                self.add_bundle(tweak)
            }
            _ => Err(Error::Unsupported(tweak.to_owned())),
        }
    }

    /// Adds what a Debian package installs where tweaks go.
    fn add_contents(&self, root: &Path) -> Result<(), Error> {
        const PLACES: &[&str] = &[
            "Library/MobileSubstrate/DynamicLibraries",
            "usr/lib",
            "Library/Frameworks",
            "Library/Application Support",
        ];
        // Rootless packages install under `/var/jb`.
        for prefix in ["", "var/jb"] {
            for place in PLACES {
                let dir = root.join(prefix).join(place);
                if dir.is_dir() {
                    self.scan(&dir)?;
                }
            }
        }
        Ok(())
    }

    fn scan(&self, dir: &Path) -> Result<(), Error> {
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let kind = entry.file_type()?;
            let path = entry.path();
            let extension = path.extension().and_then(|e| e.to_str());
            match extension {
                _ if kind.is_symlink() => {}
                Some("dylib") if kind.is_file() => self.add_library(&path)?,
                Some("framework" | "bundle" | "appex") if kind.is_dir() => {
                    self.add_bundle(&path)?
                }
                _ if kind.is_dir() => self.scan(&path)?,
                _ => {}
            }
        }
        Ok(())
    }

    fn add_library(&self, library: &Path) -> Result<(), Error> {
        fs::create_dir_all(&self.frameworks)?;
        let name = file_name(library)?;
        let copy = self.frameworks.join(&name);
        fs::copy(library, &copy)?;
        bundle_substrate(&copy)?;
        self.link(&format!("@rpath/{name}"))
    }

    fn add_bundle(&self, source: &Path) -> Result<(), Error> {
        let name = file_name(source)?;
        let destination = match source.extension().and_then(|e| e.to_str()) {
            Some("framework") => self.frameworks.join(&name),
            Some("appex") => self.app.path.join("PlugIns").join(&name),
            _ => self.app.path.join(&name),
        };
        copy_dir(source, &destination)?;
        if destination.extension().is_some_and(|e| e == "framework") {
            let framework = Bundle::open(&destination)?;
            let executable = framework.executable()?;
            if executable.is_file() {
                bundle_substrate(&executable)?;
                let executable_name = file_name(&executable)?;
                self.link(&format!("@rpath/{name}/{executable_name}"))?;
            }
        }
        Ok(())
    }

    /// Makes the app load `library` at launch.
    fn link(&self, library: &str) -> Result<(), Error> {
        let edits = LoadCommandEdits {
            dependencies: vec![Dependency {
                kind: DependencyKind::Load,
                path: library.to_owned(),
            }],
            rpaths: vec!["@executable_path/Frameworks".to_owned()],
            ..LoadCommandEdits::default()
        };
        edit(&self.app.executable()?, &edits)
    }
}

/// Points `binary` to the Cydia Substrate in the app, which is ElleKit.
fn bundle_substrate(binary: &Path) -> Result<(), Error> {
    let edits = LoadCommandEdits {
        changed_dependencies: [(
            SUBSTRATE.to_owned(),
            BUNDLED_SUBSTRATE.to_owned(),
        )]
        .into(),
        ..LoadCommandEdits::default()
    };
    edit(binary, &edits)
}

fn edit(binary: &Path, edits: &LoadCommandEdits) -> Result<(), Error> {
    let invalid = |e| Error::Executable(binary.to_owned(), e);
    let mut file = macho::MachO::parse(&fs::read(binary)?).map_err(invalid)?;
    file.edit_load_commands(edits).map_err(invalid)?;
    fs::write(binary, file.into_bytes().map_err(invalid)?)?;
    Ok(())
}

fn file_name(path: &Path) -> Result<String, Error> {
    path.file_name()
        .and_then(|name| name.to_str())
        .map(str::to_owned)
        .ok_or_else(|| Error::Unsupported(path.to_owned()))
}

/// Copies a directory, keeping its symbolic links.
fn copy_dir(source: &Path, destination: &Path) -> Result<(), Error> {
    fs::create_dir_all(destination)?;
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        let target = destination.join(entry.file_name());
        let kind = entry.file_type()?;
        if kind.is_symlink() {
            let _ = fs::remove_file(&target);
            std::os::unix::fs::symlink(fs::read_link(entry.path())?, &target)?;
        } else if kind.is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else {
            fs::copy(entry.path(), &target)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{app, executable, write_bundle};

    fn dependencies(binary: &Path) -> Vec<String> {
        let file = macho::MachO::parse(&fs::read(binary).unwrap()).unwrap();
        let slice = &file.slices()[0];
        slice
            .dependencies()
            .unwrap()
            .into_iter()
            .map(|d| d.path)
            .collect()
    }

    /// `executable()` linked to Cydia Substrate where jailbreaks put it.
    fn tweak_binary() -> Vec<u8> {
        let mut file = macho::MachO::parse(&executable()).unwrap();
        let edits = LoadCommandEdits {
            dependencies: vec![Dependency {
                kind: DependencyKind::Load,
                path: SUBSTRATE.to_owned(),
            }],
            ..LoadCommandEdits::default()
        };
        file.edit_load_commands(&edits).unwrap();
        file.into_bytes().unwrap()
    }

    #[test]
    fn adds_libraries_and_bundles_with_ellekit() {
        let dir = tempfile::tempdir().unwrap();
        let app = app(&dir.path().join("app"));
        let library = dir.path().join("Tweak.dylib");
        fs::write(&library, tweak_binary()).unwrap();
        let framework = write_bundle(
            dir.path(),
            "Kit.framework",
            &[("CFBundleExecutable", "Kit")],
        );
        fs::write(framework.path.join("Kit"), tweak_binary()).unwrap();
        std::os::unix::fs::symlink("Kit", framework.path.join("Alias"))
            .unwrap();
        let resources = dir.path().join("Res.bundle");
        fs::create_dir(&resources).unwrap();
        fs::write(resources.join("Info.plist"), "").unwrap();
        let extension = write_bundle(dir.path(), "Ext.appex", &[]);
        let empty = write_bundle(
            dir.path(),
            "Empty.framework",
            &[("CFBundleExecutable", "Empty")],
        );

        let tweaks = [
            library,
            framework.path.clone(),
            resources,
            extension.path,
            empty.path,
        ];
        inject(&app, &tweaks).unwrap();

        let linked = dependencies(&app.executable().unwrap());
        assert_eq!(
            linked,
            [
                BUNDLED_SUBSTRATE,
                "@rpath/Tweak.dylib",
                "@rpath/Kit.framework/Kit"
            ]
        );
        let copied = app.path.join("Frameworks/Tweak.dylib");
        assert_eq!(dependencies(&copied), [BUNDLED_SUBSTRATE]);
        let kit = app.path.join("Frameworks/Kit.framework");
        assert_eq!(dependencies(&kit.join("Kit")), [BUNDLED_SUBSTRATE]);
        assert!(fs::read_link(kit.join("Alias")).is_ok());
        assert!(app.path.join("Res.bundle/Info.plist").is_file());
        assert!(app.path.join("PlugIns/Ext.appex/Info.plist").is_file());
    }

    #[test]
    fn does_nothing_without_tweaks() {
        let dir = tempfile::tempdir().unwrap();
        let app = app(dir.path());
        inject(&app, &[]).unwrap();
        assert!(!app.path.join("Frameworks").exists());
    }

    #[test]
    fn refuses_other_files() {
        let dir = tempfile::tempdir().unwrap();
        let app = app(&dir.path().join("app"));
        let text = dir.path().join("readme.txt");
        fs::write(&text, "").unwrap();
        let error = inject(&app, &[text]);
        assert!(matches!(error, Err(Error::Unsupported(_))));
        let directory = dir.path().join("Fake.dylib");
        fs::create_dir(&directory).unwrap();
        let error = inject(&app, &[directory]);
        assert!(matches!(error, Err(Error::Unsupported(_))));

        let invalid = dir.path().join("Bad.dylib");
        fs::write(&invalid, "not a Mach-O").unwrap();
        let error = inject(&app, &[invalid]);
        assert!(matches!(error, Err(Error::Executable(..))));
    }
}

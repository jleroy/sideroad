//! Tweaks: libraries, frameworks, bundles and app extensions added to an
//! app, alone or in a Debian package (`.deb`). The app loads them at launch,
//! with ElleKit in place of Cydia Substrate for the tweaks that use it.

mod deb;

use std::cell::Cell;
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
// Built from https://github.com/tealbathingsuit/ellekit at 1017a0d
// (version 1.2) for iOS 15 and later, arm64 and arm64e, with the install
// name `@rpath/CydiaSubstrate.framework/CydiaSubstrate`. BSD license:
// `ellekit.LICENSE`.
const ELLEKIT: &[u8] = include_bytes!("tweaks/ellekit.deb");

/// Where tweaks link Cydia Substrate on jailbroken devices, rootful or
/// rootless.
const SUBSTRATE: &[&str] = &[
    "/Library/Frameworks/CydiaSubstrate.framework/CydiaSubstrate",
    "/var/jb/Library/Frameworks/CydiaSubstrate.framework/CydiaSubstrate",
    "/usr/lib/libsubstrate.dylib",
    "/var/jb/usr/lib/libsubstrate.dylib",
    "@rpath/libsubstrate.dylib",
];
const BUNDLED_SUBSTRATE: &str =
    "@rpath/CydiaSubstrate.framework/CydiaSubstrate";

/// Adds `tweaks` to `app`, and ElleKit if one of them uses Cydia Substrate.
pub fn inject(app: &Bundle, tweaks: &[PathBuf]) -> Result<(), Error> {
    if tweaks.is_empty() {
        return Ok(());
    }
    let work = tempfile::tempdir()?;
    let injector = Injector {
        app,
        frameworks: app.path.join("Frameworks"),
        uses_substrate: Cell::new(false),
    };
    for tweak in tweaks {
        injector.add(tweak, work.path())?;
    }
    // The tweaks load ElleKit before them, as their dependency.
    if injector.uses_substrate.get() {
        let ellekit = work.path().join("ellekit.deb");
        fs::write(&ellekit, ELLEKIT)?;
        injector.add(&ellekit, work.path())?;
    }
    Ok(())
}

struct Injector<'a> {
    app: &'a Bundle,
    frameworks: PathBuf,
    /// Whether a tweak added so far links Cydia Substrate.
    uses_substrate: Cell<bool>,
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
        let install_name = format!("@rpath/{name}");
        self.prepare(&copy, &install_name)?;
        self.link(&install_name)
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
                let executable_name = file_name(&executable)?;
                let install_name = format!("@rpath/{name}/{executable_name}");
                self.prepare(&executable, &install_name)?;
                self.link(&install_name)?;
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

    /// Gives the library `binary` the install name the app loads it with,
    /// and points it to the Cydia Substrate in the app, which is ElleKit.
    /// The dyld of iOS refuses a library whose install name doesn't end
    /// like the path it was loaded from, in apps without `get-task-allow`.
    fn prepare(&self, binary: &Path, install_name: &str) -> Result<(), Error> {
        let invalid = |e| Error::Executable(binary.to_owned(), e);
        let mut file =
            macho::MachO::parse(&fs::read(binary)?).map_err(invalid)?;
        for slice in file.slices() {
            let dependencies = slice.dependencies().map_err(invalid)?;
            if dependencies.iter().any(|d| {
                d.path == BUNDLED_SUBSTRATE || SUBSTRATE.contains(&&*d.path)
            }) {
                self.uses_substrate.set(true);
            }
        }
        let edits = LoadCommandEdits {
            changed_dependencies: SUBSTRATE
                .iter()
                .map(|path| (path.to_string(), BUNDLED_SUBSTRATE.to_owned()))
                .collect(),
            install_name: Some(install_name.to_owned()),
            ..LoadCommandEdits::default()
        };
        file.edit_load_commands(&edits).map_err(invalid)?;
        fs::write(binary, file.into_bytes().map_err(invalid)?)?;
        Ok(())
    }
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

    fn install_name(binary: &Path) -> Option<String> {
        let file = macho::MachO::parse(&fs::read(binary).unwrap()).unwrap();
        file.slices()[0].install_name().unwrap()
    }

    /// `executable()` linked to Cydia Substrate at `substrate`.
    fn tweak_binary(substrate: &str) -> Vec<u8> {
        let mut file = macho::MachO::parse(&executable()).unwrap();
        let edits = LoadCommandEdits {
            dependencies: vec![Dependency {
                kind: DependencyKind::Load,
                path: substrate.to_owned(),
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
        fs::write(&library, tweak_binary(SUBSTRATE[0])).unwrap();
        let framework = write_bundle(
            dir.path(),
            "Kit.framework",
            &[("CFBundleExecutable", "Kit")],
        );
        fs::write(framework.path.join("Kit"), tweak_binary(SUBSTRATE[3]))
            .unwrap();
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
                "@rpath/Tweak.dylib",
                "@rpath/Kit.framework/Kit",
                BUNDLED_SUBSTRATE,
            ]
        );
        let ellekit = app.path.join("Frameworks/CydiaSubstrate.framework");
        assert_eq!(
            install_name(&ellekit.join("CydiaSubstrate")).as_deref(),
            Some(BUNDLED_SUBSTRATE)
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
    fn adds_ellekit_only_for_tweaks_using_substrate() {
        let dir = tempfile::tempdir().unwrap();
        let app = app(&dir.path().join("app"));
        let library = dir.path().join("Tweak.dylib");
        fs::write(&library, tweak_binary("/usr/lib/libz.1.dylib")).unwrap();

        inject(&app, &[library]).unwrap();

        let linked = dependencies(&app.executable().unwrap());
        assert_eq!(linked, ["@rpath/Tweak.dylib"]);
        assert!(
            !app.path
                .join("Frameworks/CydiaSubstrate.framework")
                .exists()
        );
    }

    #[test]
    fn adds_ellekit_for_rootless_tweaks() {
        let dir = tempfile::tempdir().unwrap();
        let app = app(&dir.path().join("app"));
        let library = dir.path().join("Tweak.dylib");
        fs::write(&library, tweak_binary(BUNDLED_SUBSTRATE)).unwrap();

        inject(&app, &[library]).unwrap();

        let linked = dependencies(&app.executable().unwrap());
        assert_eq!(linked, ["@rpath/Tweak.dylib", BUNDLED_SUBSTRATE]);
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

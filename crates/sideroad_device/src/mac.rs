//! This Mac: its UDID, and the installation of iOS apps on it.

use std::ffi::{CStr, c_char, c_void};
use std::fs;
use std::io;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use crate::Udid;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("The app has no name")]
    MissingName,
    /// Sideroad only replaces the iOS apps it could have installed.
    #[error("{} isn't an iOS app", .0.display())]
    NotAnIosApp(PathBuf),
    #[error("Cannot move {} to the Trash: {message}", .path.display())]
    Trash { path: PathBuf, message: String },
    #[error("Cannot install the app in {}", .path.display())]
    Io {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
}

/// Where Macs keep their apps.
pub const APPLICATIONS: &str = "/Applications";

/// Installs the app in `applications`, replacing an iOS app of the same
/// name. Returns where it is.
///
/// A Mac app of the same name is moved to the Trash with `replace`, at the
/// last moment: else installing fails.
///
/// macOS opens iOS apps wrapped like the App Store installs them:
/// `MyApp.app/Wrapper/MyApp.app`, with a `WrappedBundle` link to it.
pub fn install(
    app: &Path,
    applications: &Path,
    replace: bool,
) -> Result<PathBuf, Error> {
    install_with(app, applications, replace, trash)
}

fn install_with(
    app: &Path,
    applications: &Path,
    replace: bool,
    trash: impl FnOnce(&Path) -> Result<(), String>,
) -> Result<PathBuf, Error> {
    let name = app.file_name().ok_or(Error::MissingName)?;
    let in_the_way = mac_app_in_the_way(name, applications);
    if let Some(existing) = in_the_way.clone().filter(|_| !replace) {
        return Err(Error::NotAnIosApp(existing));
    }
    let destination = applications.join(name);

    // Built next to its destination, to be moved there at once.
    let mut staging_name = std::ffi::OsString::from(".");
    staging_name.push(name);
    staging_name.push(".sideroad");
    let staging = applications.join(staging_name);
    let result = wrap(app, &staging, name).and_then(|()| {
        if let Some(existing) = in_the_way {
            trash(&existing).map_err(|message| Error::Trash {
                path: existing,
                message,
            })?;
        }
        if destination.exists() {
            fs::remove_dir_all(&destination).map_err(io_error(&destination))?;
        }
        fs::rename(&staging, &destination).map_err(io_error(&destination))
    });
    if result.is_err() {
        fs::remove_dir_all(&staging).ok();
    }
    result.map(|()| destination)
}

/// Moves the file to the Trash, like the Finder.
fn trash(path: &Path) -> Result<(), String> {
    let output = std::process::Command::new("/usr/bin/trash")
        .arg(path)
        .output()
        .map_err(|error| error.to_string())?;
    if output.status.success() {
        return Ok(());
    }
    let message = String::from_utf8_lossy(&output.stderr).trim().to_owned();
    Err(if message.is_empty() {
        output.status.to_string()
    } else {
        message
    })
}

/// What has the name `name` in `applications` and isn't an iOS app, which
/// [`install`] would have to replace.
pub fn mac_app_in_the_way(
    name: impl AsRef<Path>,
    applications: &Path,
) -> Option<PathBuf> {
    let path = applications.join(name);
    let exists = fs::symlink_metadata(&path).is_ok();
    (exists && !is_wrapped(&path)).then_some(path)
}

fn is_wrapped(app: &Path) -> bool {
    app.join("Wrapper").is_dir()
        && fs::symlink_metadata(app.join("WrappedBundle"))
            .is_ok_and(|metadata| metadata.file_type().is_symlink())
}

fn wrap(
    app: &Path,
    staging: &Path,
    name: &std::ffi::OsStr,
) -> Result<(), Error> {
    if staging.exists() {
        fs::remove_dir_all(staging).map_err(io_error(staging))?;
    }
    let wrapper = staging.join("Wrapper");
    fs::create_dir_all(&wrapper).map_err(io_error(&wrapper))?;
    copy(app, &wrapper.join(name))?;
    let link = staging.join("WrappedBundle");
    symlink(Path::new("Wrapper").join(name), &link).map_err(io_error(&link))
}

/// Copies a folder, keeping its symbolic links.
fn copy(source: &Path, destination: &Path) -> Result<(), Error> {
    fs::create_dir(destination).map_err(io_error(destination))?;
    for entry in fs::read_dir(source).map_err(io_error(source))? {
        let entry = entry.map_err(io_error(source))?;
        let path = entry.path();
        let target = destination.join(entry.file_name());
        let kind = entry.file_type().map_err(io_error(&path))?;
        if kind.is_symlink() {
            let link = fs::read_link(&path).map_err(io_error(&path))?;
            symlink(link, &target).map_err(io_error(&target))?;
        } else if kind.is_dir() {
            copy(&path, &target)?;
        } else {
            fs::copy(&path, &target).map_err(io_error(&target))?;
        }
    }
    Ok(())
}

fn io_error(path: &Path) -> impl FnOnce(io::Error) -> Error + '_ {
    move |source| Error::Io {
        path: path.to_owned(),
        source,
    }
}

type CFStringRef = *const c_void;
const UTF8: u32 = 0x0800_0100;

unsafe extern "C" {
    fn MGCopyAnswer(key: CFStringRef) -> CFStringRef;
    fn CFStringCreateWithCString(
        allocator: *const c_void,
        string: *const c_char,
        encoding: u32,
    ) -> CFStringRef;
    fn CFStringGetCString(
        string: CFStringRef,
        buffer: *mut c_char,
        size: isize,
        encoding: u32,
    ) -> bool;
    fn CFRelease(object: *const c_void);
}

/// The UDID of this Mac, under which Apple registers it, read from
/// MobileGestalt.
pub fn udid() -> Option<Udid> {
    // SAFETY: the strings are created and released here, and the buffer
    // outlives the call that fills it.
    unsafe {
        let key = CFStringCreateWithCString(
            std::ptr::null(),
            c"UniqueDeviceID".as_ptr(),
            UTF8,
        );
        if key.is_null() {
            return None;
        }
        let answer = MGCopyAnswer(key);
        CFRelease(key);
        if answer.is_null() {
            return None;
        }
        let mut buffer = [0 as c_char; 128];
        let copied = CFStringGetCString(
            answer,
            buffer.as_mut_ptr(),
            buffer.len() as isize,
            UTF8,
        );
        CFRelease(answer);
        copied.then(|| {
            Udid(
                CStr::from_ptr(buffer.as_ptr())
                    .to_string_lossy()
                    .into_owned(),
            )
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(dir: &Path) -> PathBuf {
        let app = dir.join("build/MyApp.app");
        fs::create_dir_all(app.join("Frameworks/F.framework")).unwrap();
        fs::write(app.join("MyApp"), "binary").unwrap();
        fs::write(app.join("Frameworks/F.framework/F"), "framework").unwrap();
        symlink("F", app.join("Frameworks/F.framework/Current")).unwrap();
        app
    }

    #[test]
    fn installs_and_replaces_ios_apps() {
        let dir = tempfile::tempdir().unwrap();
        let applications = dir.path().join("Applications");
        fs::create_dir(&applications).unwrap();
        let app = app(dir.path());

        let installed = install(&app, &applications, false).unwrap();
        assert_eq!(installed, applications.join("MyApp.app"));
        assert_eq!(mac_app_in_the_way("MyApp.app", &applications), None);
        let wrapped = installed.join("WrappedBundle");
        assert_eq!(
            fs::read_link(&wrapped).unwrap(),
            Path::new("Wrapper/MyApp.app")
        );
        assert_eq!(fs::read(wrapped.join("MyApp")).unwrap(), b"binary");
        let link = wrapped.join("Frameworks/F.framework/Current");
        assert_eq!(fs::read_link(link).unwrap(), Path::new("F"));

        fs::write(app.join("MyApp"), "new binary").unwrap();
        install(&app, &applications, false).unwrap();
        let binary = installed.join("Wrapper/MyApp.app/MyApp");
        assert_eq!(fs::read(binary).unwrap(), b"new binary");
        let names: Vec<_> = fs::read_dir(&applications)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(names, ["MyApp.app"]);
    }

    #[test]
    fn replaces_mac_apps_only_when_asked() {
        let dir = tempfile::tempdir().unwrap();
        let applications = dir.path().join("Applications");
        let mac_app = applications.join("MyApp.app/Contents");
        fs::create_dir_all(&mac_app).unwrap();
        let app = app(dir.path());

        let result = install(&app, &applications, false);
        assert!(matches!(result, Err(Error::NotAnIosApp(_))));
        assert!(mac_app.is_dir());
        assert_eq!(
            mac_app_in_the_way("MyApp.app", &applications),
            Some(applications.join("MyApp.app"))
        );
        assert_eq!(mac_app_in_the_way("Other.app", &applications), None);
        assert!(matches!(
            install(Path::new("/"), &applications, false),
            Err(Error::MissingName)
        ));

        // The Mac app stays when it can't go to the Trash.
        let refuse = |_: &Path| Err("refused".to_owned());
        let result = install_with(&app, &applications, true, refuse);
        let Err(Error::Trash { path, message }) = result else {
            panic!("{result:?}");
        };
        assert_eq!(path, applications.join("MyApp.app"));
        assert_eq!(message, "refused");
        assert!(mac_app.is_dir());
        assert!(!applications.join(".MyApp.app.sideroad").exists());

        let mut trashed = None;
        let trash = |path: &Path| {
            trashed = Some(path.to_owned());
            fs::remove_dir_all(path).map_err(|e| e.to_string())
        };
        let installed = install_with(&app, &applications, true, trash).unwrap();
        assert_eq!(trashed, Some(installed.clone()));
        assert!(installed.join("Wrapper/MyApp.app/MyApp").is_file());
    }

    #[test]
    fn reports_files_that_cannot_go_to_the_trash() {
        let dir = tempfile::tempdir().unwrap();
        let message = trash(&dir.path().join("missing")).unwrap_err();
        assert!(!message.is_empty());
    }

    #[test]
    fn cleans_up_after_a_failure() {
        let dir = tempfile::tempdir().unwrap();
        let applications = dir.path().join("Applications");
        fs::create_dir(&applications).unwrap();
        // A leftover of an interrupted installation.
        let staging = applications.join(".MyApp.app.sideroad");
        fs::create_dir(&staging).unwrap();

        let missing = dir.path().join("MyApp.app");
        let result = install(&missing, &applications, false);
        assert!(matches!(result, Err(Error::Io { .. })));
        assert!(!staging.exists());
        let message = result.unwrap_err().to_string();
        assert!(message.starts_with("Cannot install the app in"));
    }

    #[test]
    fn reads_the_udid_of_this_mac() {
        let udid = udid().unwrap();
        assert!(!udid.0.is_empty());
    }
}

//! Installation of apps on iOS devices.

use std::path::Path;

use idevice::afc::AfcClient;
use idevice::afc::opcode::AfcFopenMode;
use idevice::installation_proxy::InstallationProxyClient;
use idevice::{IdeviceError, IdeviceService};
use tokio::io::AsyncReadExt;

use crate::Device;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Cannot read the package")]
    Package(#[source] std::io::Error),
    #[error("Cannot send the app to the device")]
    Transfer(#[source] IdeviceError),
    #[error("The device didn't install the app")]
    Installation(#[source] IdeviceError),
}

/// Progress of an installation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Progress {
    /// `sent` bytes of the package out of `total` are on the device.
    Sending { sent: u64, total: u64 },
    /// The device is installing the app. Stopping now could leave it half
    /// installed.
    Installing { percent: u64 },
}

/// Where installd takes the packages to install, in the AFC jail.
const STAGING: &str = "PublicStaging";
/// Size of the writes, the largest AFC packet: the progress is reported
/// after each one.
const CHUNK: usize = 1024 * 1024;

/// Sends the package (an `.ipa`) to the device, then installs its app.
///
/// One file goes faster than the files of the app one by one, each of which
/// costs round trips, especially over Wi-Fi.
pub async fn install(
    device: &Device,
    package: &Path,
    bundle_identifier: &str,
    progress: impl Fn(Progress),
) -> Result<(), Error> {
    let file = tokio::fs::File::open(package)
        .await
        .map_err(Error::Package)?;
    let provider = device.provider();
    let mut afc = AfcClient::connect(&provider)
        .await
        .map_err(Error::Transfer)?;
    let remote = format!("{STAGING}/Sideroad.ipa");
    send(&mut afc, file, &remote, &progress).await?;

    let mut proxy = InstallationProxyClient::connect(&provider)
        .await
        .map_err(Error::Installation)?;
    let options = plist::Value::Dictionary(plist::Dictionary::from_iter([(
        "CFBundleIdentifier".to_owned(),
        plist::Value::from(bundle_identifier),
    )]));
    let installed = proxy
        .install_with_callback(
            remote.as_str(),
            Some(options),
            |(percent, ())| {
                progress(Progress::Installing { percent });
                async {}
            },
            (),
        )
        .await;
    // installd usually removes it already.
    afc.remove(remote).await.ok();
    installed.map_err(Error::Installation)
}

async fn send(
    afc: &mut AfcClient,
    mut file: tokio::fs::File,
    remote: &str,
    progress: &impl Fn(Progress),
) -> Result<(), Error> {
    let total = file.metadata().await.map_err(Error::Package)?.len();

    // Fails when the folder already exists.
    afc.mk_dir(STAGING).await.ok();
    let mut remote = afc
        .open(remote, AfcFopenMode::WrOnly)
        .await
        .map_err(Error::Transfer)?;
    let mut buffer = vec![0; CHUNK];
    let mut sent = 0;
    progress(Progress::Sending { sent, total });
    loop {
        let read = file.read(&mut buffer).await.map_err(Error::Package)?;
        if read == 0 {
            break;
        }
        remote
            .write_entire(&buffer[..read])
            .await
            .map_err(Error::Transfer)?;
        sent += read as u64;
        progress(Progress::Sending { sent, total });
    }
    remote.close().await.map_err(Error::Transfer)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Udid;
    use crate::testing::{FakeDevice, FakeUsbmuxd};

    #[tokio::test]
    async fn reports_what_failed() {
        let usbmuxd = FakeUsbmuxd::start(vec![FakeDevice::usb(1, "A")]);
        let device = usbmuxd.usbmuxd.device(&Udid("A".into())).await.unwrap();
        let dir = tempfile::tempdir().unwrap();
        let package = dir.path().join("App.ipa");
        let result = install(&device, &package, "a.b", |_| {}).await;
        assert!(matches!(result, Err(Error::Package(_))));

        // The fake device only has a lockdown service.
        std::fs::write(&package, b"PK").unwrap();
        let result = install(&device, &package, "a.b", |_| {}).await;
        assert!(matches!(result, Err(Error::Transfer(_))));
    }
}

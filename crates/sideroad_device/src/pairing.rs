//! Pairing: trusting this Mac, and the pairing files that apps such as
//! SideStore use to reach the device on their own.

mod apps;

use std::path::Path;

use idevice::afc::opcode::AfcFopenMode;
use idevice::core_device_proxy::CoreDeviceProxy;
use idevice::house_arrest::HouseArrestClient;
use idevice::lockdown::LockdownClient;
use idevice::remote_pairing::{RemotePairingClient, RpPairingFile};
use idevice::rsd::RsdHandshake;
use idevice::tcp::handle::{AdapterHandle, StreamHandle};
use idevice::{IdeviceError, IdeviceService, RemoteXpcClient};

pub use apps::{InstalledApp, PairingApp, installed_apps};

use crate::{Connection, Device};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// iOS only asks to trust a computer connected with a cable.
    #[error("The device must be connected with a cable")]
    NeedsCable,
    #[error("Cannot reach usbmuxd")]
    Usbmuxd(#[source] IdeviceError),
    /// iOS then refuses at once until the cable is connected again.
    #[error("The user didn't trust this Mac on the device")]
    Denied,
    #[error("The device is locked")]
    Locked,
    #[error("The device didn't pair with this Mac")]
    Lockdown(#[source] IdeviceError),
    #[error("The device didn't pair remotely with this Mac")]
    RemotePairing(#[source] IdeviceError),
    #[error("The device has no remote pairing service")]
    MissingTunnelService,
    #[error("Cannot list the apps of the device")]
    Apps(#[source] IdeviceError),
    #[error("Cannot write in the documents of the app")]
    Documents(#[source] IdeviceError),
}

/// Pairs the device with this Mac again: iOS asks whether to trust it.
/// usbmuxd keeps the new pairing record.
pub async fn trust(device: &Device) -> Result<(), Error> {
    if device.connection != Connection::Usb {
        return Err(Error::NeedsCable);
    }
    let mut usbmuxd = device
        .usbmuxd()
        .0
        .connect(0)
        .await
        .map_err(Error::Usbmuxd)?;
    let buid = usbmuxd.get_buid().await.map_err(Error::Usbmuxd)?;
    let mut lockdown = LockdownClient::connect(&device.provider())
        .await
        .map_err(Error::Lockdown)?;
    let host = uuid::Uuid::new_v4().to_string().to_uppercase();
    let mut record = lockdown
        .pair(host, buid, None)
        .await
        .map_err(pairing_error)?;
    record.udid = Some(device.udid.0.clone());
    let record = record.serialize().map_err(Error::Lockdown)?;
    usbmuxd
        .save_pair_record(&device.udid.0, record)
        .await
        .map_err(Error::Usbmuxd)
}

fn pairing_error(error: IdeviceError) -> Error {
    match error {
        IdeviceError::UserDeniedPairing => Error::Denied,
        IdeviceError::PasswordProtected => Error::Locked,
        error => Error::Lockdown(error),
    }
}

/// Service that pairs computers remotely, inside the tunnel of CoreDevice.
const TUNNEL_SERVICE: &str =
    "com.apple.internal.dt.coredevice.untrusted.tunnelservice";

/// The remote pairing record of this Mac with the device: `stored` if the
/// device still accepts it, else a new one, which the device shows under
/// `host_name`.
///
/// Apps such as SideStore take it as their pairing file.
pub async fn remote_pairing_record(
    device: &Device,
    stored: Option<&[u8]>,
    host_name: &str,
) -> Result<Vec<u8>, Error> {
    let proxy = CoreDeviceProxy::connect(&device.provider())
        .await
        .map_err(Error::RemotePairing)?;
    let rsd_port = proxy.tunnel_info().server_rsd_port;
    let mut adapter = proxy
        .create_software_tunnel()
        .map_err(Error::RemotePairing)?
        .to_async_handle();
    let stream = adapter
        .connect(rsd_port)
        .await
        .map_err(|e| Error::RemotePairing(e.into()))?;
    let handshake = RsdHandshake::new(stream)
        .await
        .map_err(Error::RemotePairing)?;
    let port = handshake
        .services
        .get(TUNNEL_SERVICE)
        .ok_or(Error::MissingTunnelService)?
        .port;

    if let Some(bytes) = stored
        && let Ok(mut record) = RpPairingFile::from_bytes(bytes)
        && verify(&mut adapter, port, host_name, &mut record)
            .await
            .is_ok()
    {
        return Ok(bytes.to_vec());
    }

    let mut record = RpPairingFile::generate(host_name);
    // Derived from the name otherwise: the device tells the pairings apart
    // by it.
    record.identifier = uuid::Uuid::new_v4().to_string().to_uppercase();
    let xpc = open(&mut adapter, port)
        .await
        .map_err(Error::RemotePairing)?;
    // Over USB, the device accepts this code for its untrusted tunnel.
    RemotePairingClient::new(xpc, host_name, &mut record)
        .connect(async |_| "000000".to_owned(), ())
        .await
        .map_err(Error::RemotePairing)?;
    // Checks that the device kept the pairing.
    verify(&mut adapter, port, host_name, &mut record)
        .await
        .map_err(Error::RemotePairing)?;
    Ok(record.to_bytes())
}

async fn open(
    adapter: &mut AdapterHandle,
    port: u16,
) -> Result<RemoteXpcClient<StreamHandle>, IdeviceError> {
    let stream = adapter.connect(port).await?;
    let mut xpc = RemoteXpcClient::new(stream).await?;
    xpc.do_handshake().await?;
    // The device first sends its properties, which aren't needed.
    let _ = xpc.recv_root().await;
    Ok(xpc)
}

async fn verify(
    adapter: &mut AdapterHandle,
    port: u16,
    host_name: &str,
    record: &mut RpPairingFile,
) -> Result<(), IdeviceError> {
    let xpc = open(adapter, port).await?;
    let mut client = RemotePairingClient::new(xpc, host_name, record);
    client.attempt_pair_verify().await?;
    client.validate_pairing().await
}

/// Writes `contents` at `path` in the documents of the app.
pub async fn send_pairing_file(
    device: &Device,
    bundle_identifier: &str,
    path: &str,
    contents: &[u8],
) -> Result<(), Error> {
    let house_arrest = HouseArrestClient::connect(&device.provider())
        .await
        .map_err(Error::Documents)?;
    let mut afc = house_arrest
        .vend_documents(bundle_identifier)
        .await
        .map_err(Error::Documents)?;
    let folders = Path::new(path).ancestors().skip(1).collect::<Vec<_>>();
    for folder in folders.into_iter().rev() {
        let folder = folder.to_string_lossy();
        if folder != "/" && !folder.is_empty() {
            afc.mk_dir(folder).await.map_err(Error::Documents)?;
        }
    }
    let mut file = afc
        .open(path, AfcFopenMode::Wr)
        .await
        .map_err(Error::Documents)?;
    file.write_entire(contents)
        .await
        .map_err(Error::Documents)?;
    file.close().await.map_err(Error::Documents)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Udid;
    use crate::testing::{FakeDevice, FakeUsbmuxd};

    #[tokio::test]
    async fn reports_what_failed() {
        let usbmuxd = FakeUsbmuxd::start(vec![
            FakeDevice::usb(1, "A"),
            FakeDevice::network(2, "B"),
        ]);
        let a = usbmuxd.usbmuxd.device(&Udid("A".into())).await.unwrap();
        let b = usbmuxd.usbmuxd.device(&Udid("B".into())).await.unwrap();

        assert!(matches!(trust(&b).await, Err(Error::NeedsCable)));
        // The fake daemon doesn't know `ReadBUID`.
        assert!(matches!(trust(&a).await, Err(Error::Usbmuxd(_))));
        // The fake devices only have a lockdown service.
        assert!(matches!(
            remote_pairing_record(&a, None, "Mac").await,
            Err(Error::RemotePairing(_))
        ));
        assert!(matches!(
            send_pairing_file(&a, "a.b", "/Documents/p.plist", b"").await,
            Err(Error::Documents(_))
        ));
    }

    #[test]
    fn tells_why_the_device_did_not_pair() {
        use IdeviceError::*;
        let error = pairing_error;
        assert!(matches!(error(UserDeniedPairing), Error::Denied));
        assert!(matches!(error(PasswordProtected), Error::Locked));
        assert!(matches!(
            error(PairingDialogResponsePending),
            Error::Lockdown(PairingDialogResponsePending)
        ));
    }
}

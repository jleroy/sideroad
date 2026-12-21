//! A fake usbmuxd on a Unix socket, with devices whose lockdown service
//! answers `GetValue`.

use std::sync::{Arc, Mutex};

use idevice::usbmuxd::UsbmuxdAddr;
use plist::{Dictionary, Value};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::{UnixListener, UnixStream};

use crate::Usbmuxd;

const LOCKDOWN_PORT: u16 = 62078;

#[derive(Clone)]
pub struct FakeDevice {
    id: u32,
    udid: String,
    network: bool,
    values: Dictionary,
    refuses_connections: bool,
}

impl FakeDevice {
    pub fn usb(id: u32, udid: &str) -> Self {
        Self {
            id,
            udid: udid.into(),
            network: false,
            values: Dictionary::new(),
            refuses_connections: false,
        }
    }

    pub fn network(id: u32, udid: &str) -> Self {
        Self {
            network: true,
            ..Self::usb(id, udid)
        }
    }

    pub fn with_values(mut self, values: &[(&str, &str)]) -> Self {
        for (key, value) in values {
            self.values.insert((*key).into(), (*value).into());
        }
        self
    }

    pub fn refusing_connections(mut self) -> Self {
        self.refuses_connections = true;
        self
    }

    fn attached(&self) -> Dictionary {
        let mut properties = Dictionary::new();
        properties.insert("SerialNumber".into(), self.udid.clone().into());
        if self.network {
            properties.insert("ConnectionType".into(), "Network".into());
            // sockaddr_in as macOS writes it: length, family, port, address.
            let address = [16, 2, 0, 0, 192, 168, 1, 2, 0, 0, 0, 0, 0, 0, 0, 0];
            properties
                .insert("NetworkAddress".into(), Value::Data(address.to_vec()));
        } else {
            properties.insert("ConnectionType".into(), "USB".into());
        }
        let mut device = Dictionary::new();
        device.insert("MessageType".into(), "Attached".into());
        device.insert("DeviceID".into(), self.id.into());
        device.insert("Properties".into(), properties.into());
        device
    }
}

#[derive(Default)]
struct State {
    devices: Vec<FakeDevice>,
    /// Messages sent after `Listen`, before closing the connection.
    events: Vec<Dictionary>,
}

pub struct FakeUsbmuxd {
    pub usbmuxd: Usbmuxd,
    state: Arc<Mutex<State>>,
    _dir: tempfile::TempDir,
}

impl FakeUsbmuxd {
    /// Starts the daemon in the current Tokio runtime.
    pub fn start(devices: Vec<FakeDevice>) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("usbmuxd");
        let listener = UnixListener::bind(&path).unwrap();
        let state = Arc::new(Mutex::new(State {
            devices,
            events: Vec::new(),
        }));
        let shared = state.clone();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                tokio::spawn(serve(stream, shared.clone()));
            }
        });
        Self {
            usbmuxd: Usbmuxd(UsbmuxdAddr::UnixSocket(
                path.to_string_lossy().into_owned(),
            )),
            state,
            _dir: dir,
        }
    }

    /// Reports the device as connected while listening.
    pub fn attach_later(&self, device: FakeDevice) {
        self.state.lock().unwrap().events.push(device.attached());
    }

    /// Reports the connection as gone while listening.
    pub fn detach_later(&self, id: u32) {
        let mut message = Dictionary::new();
        message.insert("MessageType".into(), "Detached".into());
        message.insert("DeviceID".into(), id.into());
        self.state.lock().unwrap().events.push(message);
    }
}

async fn serve(mut stream: UnixStream, state: Arc<Mutex<State>>) {
    // Like usbmuxd, which only reports the devices connected over Wi-Fi to
    // clients that gave their version on the connection.
    let mut knows_version = false;
    while let Some(request) = read_packet(&mut stream).await {
        knows_version |= request.contains_key("kLibUSBMuxVersion");
        let kind = request.get("MessageType").and_then(Value::as_string);
        match kind.unwrap_or_default() {
            "ListDevices" => {
                let devices: Vec<Value> = state
                    .lock()
                    .unwrap()
                    .devices
                    .iter()
                    .map(|d| d.attached().into())
                    .collect();
                let mut response = Dictionary::new();
                response.insert("DeviceList".into(), devices.into());
                write_packet(&mut stream, &response).await;
            }
            "Listen" => {
                write_packet(&mut stream, &result(0)).await;
                let events = state.lock().unwrap().events.clone();
                for event in events {
                    let over_network = event
                        .get("Properties")
                        .and_then(Value::as_dictionary)
                        .and_then(|p| p.get("ConnectionType"))
                        .and_then(Value::as_string)
                        == Some("Network");
                    if knows_version || !over_network {
                        write_packet(&mut stream, &event).await;
                    }
                }
                return;
            }
            "Connect" => {
                let id = request
                    .get("DeviceID")
                    .and_then(Value::as_unsigned_integer);
                let port = request
                    .get("PortNumber")
                    .and_then(Value::as_unsigned_integer)
                    .map(|port| u16::from_be(port as u16));
                let device = state
                    .lock()
                    .unwrap()
                    .devices
                    .iter()
                    .find(|d| Some(u64::from(d.id)) == id)
                    .cloned();
                match device {
                    Some(device)
                        if port == Some(LOCKDOWN_PORT)
                            && !device.refuses_connections =>
                    {
                        write_packet(&mut stream, &result(0)).await;
                        lockdown(&mut stream, &device).await;
                    }
                    _ => write_packet(&mut stream, &result(3)).await,
                }
                return;
            }
            _ => write_packet(&mut stream, &result(1)).await,
        }
    }
}

fn result(number: u64) -> Dictionary {
    let mut response = Dictionary::new();
    response.insert("MessageType".into(), "Result".into());
    response.insert("Number".into(), number.into());
    response
}

async fn read_packet(
    stream: &mut (impl AsyncRead + Unpin),
) -> Option<Dictionary> {
    let mut header = [0; 16];
    stream.read_exact(&mut header).await.ok()?;
    let size = u32::from_le_bytes(header[..4].try_into().unwrap()) as usize;
    let mut body = vec![0; size - 16];
    stream.read_exact(&mut body).await.ok()?;
    plist::from_bytes(&body).ok()
}

async fn write_packet(
    stream: &mut (impl AsyncWrite + Unpin),
    message: &Dictionary,
) {
    let mut body = Vec::new();
    plist::to_writer_xml(&mut body, message).unwrap();
    let mut packet = Vec::new();
    packet.extend_from_slice(&(body.len() as u32 + 16).to_le_bytes());
    packet.extend_from_slice(&1u32.to_le_bytes());
    packet.extend_from_slice(&8u32.to_le_bytes());
    packet.extend_from_slice(&0u32.to_le_bytes());
    packet.extend_from_slice(&body);
    stream.write_all(&packet).await.unwrap();
}

/// Answers the lockdown requests of a client: big-endian length, then an
/// XML property list.
async fn lockdown(stream: &mut UnixStream, device: &FakeDevice) {
    loop {
        let mut length = [0; 4];
        if stream.read_exact(&mut length).await.is_err() {
            return;
        }
        let mut body = vec![0; u32::from_be_bytes(length) as usize];
        stream.read_exact(&mut body).await.unwrap();
        let request: Dictionary = plist::from_bytes(&body).unwrap();
        let name = request.get("Request").cloned().unwrap();
        let mut response = Dictionary::new();
        response.insert("Request".into(), name);
        response.insert("Value".into(), device.values.clone().into());
        let mut body = Vec::new();
        plist::to_writer_xml(&mut body, &response).unwrap();
        stream
            .write_all(&(body.len() as u32).to_be_bytes())
            .await
            .unwrap();
        stream.write_all(&body).await.unwrap();
    }
}

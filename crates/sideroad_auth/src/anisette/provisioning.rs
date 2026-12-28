//! Provisioning: the server runs ADI and talks to it over a WebSocket,
//! while we relay its messages to Apple.

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use futures_util::{SinkExt, StreamExt};
use plist::{Dictionary, Value};
use serde::Deserialize;
use serde_json::json;
use tokio_tungstenite::tungstenite::Message;

use super::{
    Anisette, CLIENT_APP_HEADERS, ClientInfo, Error, Identity, SERIAL_NUMBER,
    XCODE_VERSION, client_time, identity,
};

/// Messages of the server.
#[derive(Deserialize)]
#[serde(tag = "result")]
enum ServerMessage {
    GiveIdentifier,
    GiveStartProvisioningData,
    GiveEndProvisioningData { cpim: String },
    ProvisioningSuccess { adi_pb: String },
}

impl Anisette {
    /// Provisions the machine `device_id` and saves its new identity.
    pub(super) async fn provision(
        &self,
        client: &ClientInfo,
        device_id: [u8; 16],
    ) -> Result<Identity, Error> {
        let lookup = self
            .apple_request(self.http.get(&self.lookup_url), client, &device_id)
            .send()
            .await?
            .bytes()
            .await?;
        let lookup = parse_plist(&lookup)?;
        let start_url = string_at(&lookup, &["urls", "midStartProvisioning"])?;
        let end_url = string_at(&lookup, &["urls", "midFinishProvisioning"])?;

        let socket_url = format!("{}/v3/provisioning_session", self.server)
            .replacen("https://", "wss://", 1)
            .replacen("http://", "ws://", 1);
        let (mut socket, _) =
            tokio_tungstenite::connect_async(&socket_url).await?;

        loop {
            let message = socket.next().await.ok_or_else(ended_early)??;
            let text = match message {
                Message::Text(text) => text,
                Message::Close(_) => return Err(ended_early()),
                _ => continue,
            };
            let message: ServerMessage = serde_json::from_str(&text)
                .map_err(|e| Error::Parsing(e.to_string()))?;
            let answer = match message {
                ServerMessage::GiveIdentifier => {
                    json!({ "identifier": BASE64.encode(device_id) })
                }
                ServerMessage::GiveStartProvisioningData => {
                    let response = self
                        .post_to_apple(start_url, client, &device_id, None)
                        .await?;
                    let spim = string_at(&response, &["Response", "spim"])?;
                    json!({ "spim": spim })
                }
                ServerMessage::GiveEndProvisioningData { cpim } => {
                    let response = self
                        .post_to_apple(end_url, client, &device_id, Some(cpim))
                        .await?;
                    json!({
                        "ptm": string_at(&response, &["Response", "ptm"])?,
                        "tk": string_at(&response, &["Response", "tk"])?,
                    })
                }
                ServerMessage::ProvisioningSuccess { adi_pb } => {
                    let provisioning_data = BASE64
                        .decode(adi_pb.trim())
                        .map_err(|e| Error::Parsing(e.to_string()))?;
                    // Ignore a failed close: we have what we need.
                    let _ = socket.close(None).await;
                    let identity = Identity {
                        device_id,
                        provisioning_data,
                    };
                    self.store.save_identity(&identity);
                    return Ok(identity);
                }
            };
            socket.send(Message::text(answer.to_string())).await?;
        }
    }

    /// Sends the provisioning data to Apple and returns its answer.
    async fn post_to_apple(
        &self,
        url: &str,
        client: &ClientInfo,
        device_id: &[u8; 16],
        cpim: Option<String>,
    ) -> Result<Value, Error> {
        let mut request = Dictionary::new();
        if let Some(cpim) = cpim {
            request.insert("cpim".to_owned(), Value::String(cpim));
        }
        let body = Dictionary::from_iter([
            ("Header".to_owned(), Value::Dictionary(Dictionary::new())),
            ("Request".to_owned(), Value::Dictionary(request)),
        ]);
        let mut buffer = Vec::new();
        // Writing to memory can't fail.
        let _ = Value::Dictionary(body).to_writer_xml(&mut buffer);
        let response = self
            .apple_request(self.http.post(url), client, device_id)
            .body(buffer)
            .send()
            .await?
            .bytes()
            .await?;
        let response = parse_plist(&response)?;
        check_status(&response)?;
        Ok(response)
    }

    /// Adds the headers of a provisioning request to Apple: the same Mac
    /// and app as at sign-in, or Apple refuses the identity (-29004).
    fn apple_request(
        &self,
        mut builder: reqwest::RequestBuilder,
        client: &ClientInfo,
        device_id: &[u8; 16],
    ) -> reqwest::RequestBuilder {
        for (name, value) in CLIENT_APP_HEADERS {
            builder = builder.header(name, value);
        }
        builder
            .header("X-Mme-Client-Info", &client.client_info)
            .header("X-Apple-I-SRL-NO", SERIAL_NUMBER)
            .header("X-Xcode-Version", XCODE_VERSION)
            .header("X-Apple-App-Info", "com.apple.gs.xcode.auth")
            .header("User-Agent", &client.user_agent)
            .header("Content-Type", "text/x-xml-plist")
            .header("X-Apple-I-MD-LU", identity::local_user_id(device_id))
            .header("X-Mme-Device-Id", identity::device_uuid(device_id))
            .header("X-Apple-I-Client-Time", client_time())
            .header("X-Apple-I-TimeZone", "UTC")
            .header("X-Apple-Locale", "en_US")
    }
}

fn ended_early() -> Error {
    Error::Server("the provisioning session ended early".to_owned())
}

fn parse_plist(bytes: &[u8]) -> Result<Value, Error> {
    Value::from_reader(std::io::Cursor::new(bytes))
        .map_err(|e| Error::Parsing(e.to_string()))
}

/// String at `path` in a plist.
fn string_at<'a>(value: &'a Value, path: &[&str]) -> Result<&'a str, Error> {
    let mut current = value;
    for key in path {
        current = current
            .as_dictionary()
            .and_then(|dictionary| dictionary.get(key))
            .ok_or_else(|| Error::Parsing(format!("no {key}")))?;
    }
    current.as_string().ok_or_else(|| {
        Error::Parsing(format!("{} isn't a string", path.join(".")))
    })
}

/// Fails with Apple's error, if its answer reports one.
fn check_status(value: &Value) -> Result<(), Error> {
    let status = value
        .as_dictionary()
        .and_then(|dictionary| dictionary.get("Response"))
        .and_then(Value::as_dictionary)
        .and_then(|response| response.get("Status"))
        .and_then(Value::as_dictionary);
    let code = status
        .and_then(|status| status.get("ec"))
        .and_then(Value::as_signed_integer)
        .unwrap_or(0);
    if code == 0 {
        return Ok(());
    }
    let message = status
        .and_then(|status| status.get("em"))
        .and_then(Value::as_string)
        .unwrap_or_default()
        .to_owned();
    Err(Error::Apple { code, message })
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::testing::{FakeAnisette, MemoryStore, Step};

    async fn provision(server: &FakeAnisette) -> Result<Identity, Error> {
        let anisette = Anisette::new(
            crate::http_client().unwrap(),
            Some(&server.url),
            Arc::new(MemoryStore::default()),
        )
        .unwrap()
        .with_lookup_url(server.lookup_url());
        let client = anisette.client_info().await.unwrap();
        anisette.provision(&client, [1; 16]).await
    }

    #[tokio::test]
    async fn relays_the_messages_between_the_server_and_apple() {
        let server = FakeAnisette::start().await;
        let identity = provision(&server).await.unwrap();
        assert_eq!(identity.device_id, [1; 16]);
        assert_eq!(identity.provisioning_data, b"ADI-1");
        assert_eq!(server.received_cpim(), Some("CPIM".to_owned()));
        assert_eq!(server.received_ptm_tk(), Some(("PTM".into(), "TK".into())));
    }

    #[tokio::test]
    async fn reports_the_refusal_of_apple() {
        let server = FakeAnisette::start().await;
        server.refuse_provisioning(-29003, "Refused");
        let error = provision(&server).await.err().unwrap();
        assert!(matches!(
            error,
            Error::Apple { code: -29003, message } if message == "Refused"
        ));
    }

    #[tokio::test]
    async fn reports_a_session_that_ends_early() {
        let server = FakeAnisette::start().await;
        server.end_session_at(Step::Close);
        let error = provision(&server).await.err().unwrap();
        assert!(matches!(error, Error::Server(_)), "{error}");

        let server = FakeAnisette::start().await;
        server.end_session_at(Step::Disconnect);
        let error = provision(&server).await.err().unwrap();
        assert!(matches!(error, Error::WebSocket(_)), "{error}");
    }

    #[tokio::test]
    async fn reports_invalid_messages() {
        for step in [Step::InvalidMessage, Step::InvalidProvisioningData] {
            let server = FakeAnisette::start().await;
            server.end_session_at(step);
            let error = provision(&server).await.err().unwrap();
            assert!(matches!(error, Error::Parsing(_)), "{error}");
        }
    }

    #[tokio::test]
    async fn reports_an_invalid_lookup() {
        let server = FakeAnisette::start().await;
        server.break_lookup();
        let error = provision(&server).await.err().unwrap();
        assert!(matches!(error, Error::Parsing(_)), "{error}");
    }

    #[test]
    fn reads_plists() {
        assert!(matches!(parse_plist(b"nope"), Err(Error::Parsing(_))));
        let value = Value::Dictionary(Dictionary::from_iter([(
            "a".to_owned(),
            Value::Integer(1.into()),
        )]));
        assert!(matches!(string_at(&value, &["a"]), Err(Error::Parsing(_))));
        assert!(matches!(string_at(&value, &["b"]), Err(Error::Parsing(_))));
        // Apple doesn't always send a status.
        assert!(check_status(&value).is_ok());
    }
}

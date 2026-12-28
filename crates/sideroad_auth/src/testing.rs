//! Fake servers for the tests: an anisette-v3 server with Apple's
//! provisioning, and GrandSlam.

use std::sync::{Arc, Mutex};

use axum::Router;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Json, State};
use axum::response::{IntoResponse, Response};
use axum::routing::{any, get, post};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use plist::{Dictionary, Value};
use serde_json::{Value as Json_, json};

use crate::anisette::{Identity, IdentityStore};

#[cfg(test)]
mod grandslam;
#[cfg(test)]
pub use grandslam::*;

/// Anisette from `server`, with an identity kept in memory.
pub fn anisette(server: &FakeAnisette) -> crate::Anisette {
    crate::Anisette::new(
        crate::http_client().unwrap(),
        Some(&server.url),
        Arc::new(MemoryStore::default()),
    )
    .unwrap()
    .with_lookup_url(server.lookup_url())
}

/// Starts `router` on a free local port and returns its address.
pub async fn serve(router: Router) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    format!("http://{address}")
}

/// A plist response.
pub fn plist(value: Dictionary) -> Response {
    let mut buffer = Vec::new();
    Value::Dictionary(value).to_writer_xml(&mut buffer).unwrap();
    ([("Content-Type", "text/x-xml-plist")], buffer).into_response()
}

/// A dictionary from pairs.
pub fn dict<const N: usize>(pairs: [(&str, Value); N]) -> Dictionary {
    pairs.into_iter().map(|(k, v)| (k.to_owned(), v)).collect()
}

#[derive(Default)]
pub struct MemoryStore(Mutex<Option<Identity>>);

impl MemoryStore {
    pub fn with(identity: Identity) -> Self {
        Self(Mutex::new(Some(identity)))
    }

    pub fn saved(&self) -> Option<Identity> {
        self.0.lock().unwrap().clone()
    }
}

impl IdentityStore for MemoryStore {
    fn identity(&self) -> Option<Identity> {
        self.saved()
    }

    fn save_identity(&self, identity: &Identity) {
        *self.0.lock().unwrap() = Some(identity.clone());
    }
}

/// Where the fake server ends a provisioning session.
#[derive(Clone, Copy, PartialEq)]
pub enum Step {
    Close,
    Disconnect,
    InvalidMessage,
    InvalidProvisioningData,
}

#[derive(Default)]
struct AnisetteState {
    url: String,
    client_info: String,
    /// `adi.pb` of the machines provisioned.
    provisioned: Vec<Vec<u8>>,
    header_requests: usize,
    headers_error: Option<String>,
    hangs: bool,
    refusal: Option<(i64, String)>,
    end_at: Option<Step>,
    broken_lookup: bool,
    failing_client_info: bool,
    failing_headers: bool,
    cpim: Option<String>,
    ptm_tk: Option<(String, String)>,
}

type Shared = Arc<Mutex<AnisetteState>>;

/// An anisette-v3 server, which also plays Apple's provisioning service.
pub struct FakeAnisette {
    pub url: String,
    state: Shared,
}

const CLIENT_INFO: &str = "<MacBookPro17,1> <Mac OS X;13.1;22C65> \
     <com.apple.AuthKit/1 (com.apple.akd/1.0)>";

impl FakeAnisette {
    pub async fn start() -> Self {
        Self::start_with_client_info(CLIENT_INFO).await
    }

    pub async fn start_with_client_info(client_info: &str) -> Self {
        let state = Shared::default();
        state.lock().unwrap().client_info = client_info.to_owned();
        let router = Router::new()
            .route("/v3/client_info", get(client_info_route))
            .route("/v3/get_headers", post(headers_route))
            .route("/v3/provisioning_session", any(session_route))
            .route("/lookup", get(lookup_route))
            .route("/start", post(start_route))
            .route("/finish", post(finish_route))
            .with_state(state.clone());
        let url = serve(router).await;
        state.lock().unwrap().url = url.clone();
        Self { url, state }
    }

    pub fn lookup_url(&self) -> String {
        format!("{}/lookup", self.url)
    }

    pub fn client_info(&self) -> String {
        self.state.lock().unwrap().client_info.clone()
    }

    pub fn header_requests(&self) -> usize {
        self.state.lock().unwrap().header_requests
    }

    pub fn provisionings(&self) -> usize {
        self.state.lock().unwrap().provisioned.len()
    }

    pub fn received_cpim(&self) -> Option<String> {
        self.state.lock().unwrap().cpim.clone()
    }

    pub fn received_ptm_tk(&self) -> Option<(String, String)> {
        self.state.lock().unwrap().ptm_tk.clone()
    }

    pub fn fail_headers(&self, message: &str) {
        self.state.lock().unwrap().headers_error = Some(message.to_owned());
    }

    pub fn hang(&self) {
        self.state.lock().unwrap().hangs = true;
    }

    pub fn refuse_provisioning(&self, code: i64, message: &str) {
        self.state.lock().unwrap().refusal = Some((code, message.to_owned()));
    }

    pub fn end_session_at(&self, step: Step) {
        self.state.lock().unwrap().end_at = Some(step);
    }

    /// Answers the client info request with an HTTP error.
    pub fn fail_client_info(&self) {
        self.state.lock().unwrap().failing_client_info = true;
    }

    /// Answers the headers request with an HTTP error.
    pub fn fail_headers_request(&self) {
        self.state.lock().unwrap().failing_headers = true;
    }

    pub fn break_lookup(&self) {
        self.state.lock().unwrap().broken_lookup = true;
    }
}

async fn client_info_route(State(state): State<Shared>) -> Response {
    let state = state.lock().unwrap();
    if state.failing_client_info {
        return axum::http::StatusCode::NOT_FOUND.into_response();
    }
    let client_info = state.client_info.clone();
    Json(json!({ "client_info": client_info, "user_agent": "akd/1.0 test" }))
        .into_response()
}

async fn headers_route(
    State(state): State<Shared>,
    Json(request): Json<Json_>,
) -> Response {
    if state.lock().unwrap().hangs {
        std::future::pending::<()>().await;
    }
    let mut state = state.lock().unwrap();
    if state.failing_headers {
        return axum::http::StatusCode::BAD_GATEWAY.into_response();
    }
    let adi_pb = request["adi_pb"].as_str().unwrap_or_default();
    let adi_pb = BASE64.decode(adi_pb).unwrap_or_default();
    let response = if let Some(message) = &state.headers_error {
        json!({ "result": "GetHeadersError", "message": message })
    } else if !state.provisioned.contains(&adi_pb) {
        json!({ "result": "GetHeadersError", "message": "ADI error -45061" })
    } else {
        state.header_requests += 1;
        json!({
            "result": "Headers",
            "X-Apple-I-MD-M": "MACHINE",
            "X-Apple-I-MD": format!("OTP-{}", state.header_requests),
            "X-Apple-I-MD-RINFO": "17106176",
        })
    };
    Json(response).into_response()
}

/// Checks that a provisioning request presents a Mac and the app signing
/// in, once.
fn check_provisioning(headers: &axum::http::HeaderMap) {
    for name in [
        "X-Apple-Client-App-Name",
        "X-Apple-I-Client-Bundle-Id",
        "X-Apple-I-SRL-NO",
        "X-Mme-Client-Info",
    ] {
        assert_eq!(headers.get_all(name).iter().count(), 1, "{name}");
    }
    assert_eq!(headers["X-Apple-I-SRL-NO"], crate::anisette::SERIAL_NUMBER);
}

async fn lookup_route(
    State(state): State<Shared>,
    headers: axum::http::HeaderMap,
) -> Response {
    let state = state.lock().unwrap();
    check_provisioning(&headers);
    if state.broken_lookup {
        return plist(dict([("urls", Value::String("none".into()))]));
    }
    let urls = dict([
        (
            "midStartProvisioning",
            format!("{}/start", state.url).into(),
        ),
        (
            "midFinishProvisioning",
            format!("{}/finish", state.url).into(),
        ),
    ]);
    plist(dict([("urls", Value::Dictionary(urls))]))
}

fn apple_status(state: &AnisetteState) -> Value {
    let (code, message) = state.refusal.clone().unwrap_or((0, String::new()));
    Value::Dictionary(dict([
        ("ec", Value::Integer(code.into())),
        ("em", Value::String(message)),
    ]))
}

async fn start_route(
    State(state): State<Shared>,
    headers: axum::http::HeaderMap,
) -> Response {
    let state = state.lock().unwrap();
    check_provisioning(&headers);
    let response =
        dict([("spim", "SPIM".into()), ("Status", apple_status(&state))]);
    plist(dict([("Response", Value::Dictionary(response))]))
}

async fn finish_route(
    State(state): State<Shared>,
    headers: axum::http::HeaderMap,
    body: String,
) -> Response {
    check_provisioning(&headers);
    let mut state = state.lock().unwrap();
    let request = Value::from_reader_xml(body.as_bytes()).unwrap();
    state.cpim = request
        .as_dictionary()
        .and_then(|d| d.get("Request")?.as_dictionary()?.get("cpim"))
        .and_then(Value::as_string)
        .map(str::to_owned);
    let response = dict([
        ("ptm", "PTM".into()),
        ("tk", "TK".into()),
        ("Status", apple_status(&state)),
    ]);
    plist(dict([("Response", Value::Dictionary(response))]))
}

async fn session_route(
    State(state): State<Shared>,
    upgrade: WebSocketUpgrade,
) -> Response {
    upgrade.on_upgrade(move |socket| session(socket, state))
}

async fn session(mut socket: WebSocket, state: Shared) {
    let end_at = state.lock().unwrap().end_at;
    let send = |text: String| Message::Text(text.into());
    // Messages other than text are ignored.
    socket.send(Message::Ping(Vec::new().into())).await.unwrap();
    if end_at == Some(Step::InvalidMessage) {
        let _ = socket
            .send(send(json!({ "result": "Nope" }).to_string()))
            .await;
        return;
    }
    socket
        .send(send(json!({ "result": "GiveIdentifier" }).to_string()))
        .await
        .unwrap();
    let identifier = receive(&mut socket).await;
    assert!(identifier["identifier"].is_string());
    match end_at {
        Some(Step::Close) => {
            let _ = socket.send(Message::Close(None)).await;
            return;
        }
        Some(Step::Disconnect) => return,
        _ => {}
    }
    socket
        .send(send(
            json!({ "result": "GiveStartProvisioningData" }).to_string(),
        ))
        .await
        .unwrap();
    let Some(spim) = try_receive(&mut socket).await else {
        return;
    };
    assert_eq!(spim["spim"], "SPIM");
    let end = json!({ "result": "GiveEndProvisioningData", "cpim": "CPIM" });
    socket.send(send(end.to_string())).await.unwrap();
    let end = receive(&mut socket).await;
    let ptm_tk = (
        end["ptm"].as_str().unwrap().to_owned(),
        end["tk"].as_str().unwrap().to_owned(),
    );
    let adi_pb = if end_at == Some(Step::InvalidProvisioningData) {
        "%%%".to_owned()
    } else {
        let mut state = state.lock().unwrap();
        state.ptm_tk = Some(ptm_tk);
        let adi_pb = format!("ADI-{}", state.provisioned.len() + 1);
        state.provisioned.push(adi_pb.clone().into_bytes());
        BASE64.encode(adi_pb)
    };
    let success = json!({ "result": "ProvisioningSuccess", "adi_pb": adi_pb });
    socket.send(send(success.to_string())).await.unwrap();
}

async fn receive(socket: &mut WebSocket) -> Json_ {
    try_receive(socket).await.unwrap()
}

/// The next text message, or `None` if the client left.
async fn try_receive(socket: &mut WebSocket) -> Option<Json_> {
    loop {
        match socket.recv().await?.ok()? {
            Message::Text(text) => return serde_json::from_str(&text).ok(),
            Message::Close(_) => return None,
            _ => continue,
        }
    }
}

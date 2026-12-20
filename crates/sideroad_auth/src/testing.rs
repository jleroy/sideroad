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

async fn lookup_route(State(state): State<Shared>) -> Response {
    let state = state.lock().unwrap();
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

async fn start_route(State(state): State<Shared>) -> Response {
    let state = state.lock().unwrap();
    let response =
        dict([("spim", "SPIM".into()), ("Status", apple_status(&state))]);
    plist(dict([("Response", Value::Dictionary(response))]))
}

async fn finish_route(State(state): State<Shared>, body: String) -> Response {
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

/// What the fake GrandSlam asks after the password.
#[derive(Clone, Copy, PartialEq)]
pub enum Scenario {
    Plain,
    Device,
    Sms,
    /// The code was already sent to the devices (`hsc` 409).
    AlreadySent,
    /// An unsupported step, with or without a password-equivalent token.
    Step {
        pet: bool,
    },
}

pub const USERNAME: &str = "jane@example.com";
pub const PASSWORD: &str = "secret";
pub const CODE: &str = "123456";
pub const ADSID: &str = "000001-05-abcdef";
pub const IDMS_TOKEN: &str = "IDMS";
pub const SESSION_KEY: [u8; 32] = [5; 32];
pub const GS_TOKEN: &str = "GS-TOKEN";

/// State of the fake GrandSlam, changed by the tests.
pub struct GsaState {
    pub protocol: &'static str,
    pub scenario: Scenario,
    pub verified: bool,
    pub http_status: Option<u16>,
    pub bad_server_proof: bool,
    pub without_response: bool,
    pub without_iterations: bool,
    pub without_token: bool,
    /// Sends B = 0, which would reveal the password.
    pub zero_b: bool,
    pub failing_extras: bool,
    pub failing_push: bool,
    pub failing_sms: Option<u16>,
    pub validate_status: Option<u16>,
    pub validate_body: Option<&'static str>,
    pub pushes: usize,
    pub sms_sent: Vec<u32>,
    salt: Vec<u8>,
    a_pub: Vec<u8>,
    b: Vec<u8>,
    verifier: Vec<u8>,
}

type SharedGsa = Arc<Mutex<GsaState>>;

pub struct FakeGrandSlam {
    pub url: String,
    pub anisette: FakeAnisette,
    state: SharedGsa,
}

impl FakeGrandSlam {
    pub async fn start(scenario: Scenario) -> Self {
        let state = Arc::new(Mutex::new(GsaState {
            protocol: "s2k",
            scenario,
            verified: false,
            http_status: None,
            bad_server_proof: false,
            without_response: false,
            without_iterations: false,
            without_token: false,
            zero_b: false,
            failing_extras: false,
            failing_push: false,
            failing_sms: None,
            validate_status: None,
            validate_body: None,
            pushes: 0,
            sms_sent: Vec::new(),
            salt: b"pepper".to_vec(),
            a_pub: Vec::new(),
            b: Vec::new(),
            verifier: Vec::new(),
        }));
        let router = Router::new()
            .route("/grandslam/GsService2", post(service_route))
            .route("/grandslam/GsService2/validate", get(validate_route))
            .route("/auth", get(extras_route))
            .route("/auth/verify/trusteddevice", get(push_route))
            .route("/auth/verify/phone", axum::routing::put(sms_route))
            .route("/auth/verify/phone/securitycode", post(sms_code_route))
            .with_state(state.clone());
        let url = serve(router).await;
        let anisette = FakeAnisette::start().await;
        Self {
            url,
            anisette,
            state,
        }
    }

    pub fn set(&self, change: impl FnOnce(&mut GsaState)) {
        change(&mut self.state.lock().unwrap());
    }

    pub fn get<T>(&self, read: impl FnOnce(&GsaState) -> T) -> T {
        read(&self.state.lock().unwrap())
    }

    pub fn grandslam(&self) -> crate::GrandSlam {
        let anisette = crate::Anisette::new(
            crate::http_client().unwrap(),
            Some(&self.anisette.url),
            Arc::new(MemoryStore::default()),
        )
        .unwrap()
        .with_lookup_url(self.anisette.lookup_url());
        crate::GrandSlam::new(
            crate::http_client().unwrap(),
            Arc::new(anisette),
            crate::Locale::default(),
        )
        .with_url(self.url.clone())
    }
}

fn apple_error(code: i64, message: &str) -> Value {
    Value::Dictionary(dict([
        ("ec", Value::Integer(code.into())),
        ("em", message.into()),
    ]))
}

fn service_response(response: Dictionary) -> Response {
    plist(dict([("Response", Value::Dictionary(response))]))
}

/// Checks the identity token of the two-factor requests.
fn check_identity(headers: &axum::http::HeaderMap) {
    let token = headers["X-Apple-Identity-Token"].to_str().unwrap();
    let token = BASE64.decode(token).unwrap();
    assert_eq!(token, format!("{ADSID}:{IDMS_TOKEN}").as_bytes());
}

async fn service_route(
    State(state): State<SharedGsa>,
    body: String,
) -> Response {
    use sha2::Sha256;
    use srp::groups::G2048;

    let mut state = state.lock().unwrap();
    if let Some(status) = state.http_status {
        return axum::http::StatusCode::from_u16(status)
            .unwrap()
            .into_response();
    }
    if state.without_response {
        return plist(dict([]));
    }
    let body = Value::from_reader_xml(body.as_bytes()).unwrap();
    let request = body.as_dictionary().unwrap()["Request"]
        .as_dictionary()
        .unwrap();
    assert!(
        request["cpd"]
            .as_dictionary()
            .unwrap()
            .contains_key("X-Apple-I-MD")
    );
    let text = |key: &str| request[key].as_string().unwrap().to_owned();
    let bytes = |key: &str| request[key].as_data().unwrap().to_vec();
    match text("o").as_str() {
        "init" => {
            assert_eq!(text("u"), USERNAME);
            state.a_pub = bytes("A2k");
            let key = crate::grandslam::srp::password_key(
                PASSWORD,
                &state.salt,
                100,
                state.protocol,
            );
            let client = srp::Client::<G2048, Sha256>::new_with_options(false);
            state.verifier =
                client.compute_verifier(USERNAME.as_bytes(), &key, &state.salt);
            state.b = vec![7; 32];
            let server = srp::Server::<G2048, Sha256>::new();
            let b_pub =
                server.compute_public_ephemeral(&state.b, &state.verifier);
            let mut response = dict([
                ("s", Value::Data(state.salt.clone())),
                ("B", Value::Data(if state.zero_b { vec![0] } else { b_pub })),
                ("c", "COOKIE".into()),
                ("sp", state.protocol.into()),
                ("Status", apple_error(0, "")),
            ]);
            if !state.without_iterations {
                response.insert("i".to_owned(), Value::Integer(100.into()));
            }
            service_response(response)
        }
        "complete" => {
            assert_eq!(text("c"), "COOKIE");
            let server = srp::Server::<G2048, Sha256>::new();
            let verifier = server
                .process_reply(
                    USERNAME.as_bytes(),
                    &state.salt,
                    &state.b,
                    &state.verifier,
                    &state.a_pub,
                )
                .unwrap();
            if verifier.verify_client(&bytes("M1")).is_err() {
                return service_response(dict([(
                    "Status",
                    apple_error(
                        -22406,
                        "Your Apple Account or password was incorrect.",
                    ),
                )]));
            }
            let mut spd = dict([
                ("adsid", ADSID.into()),
                ("GsIdmsToken", IDMS_TOKEN.into()),
                ("sk", Value::Data(SESSION_KEY.to_vec())),
                ("c", Value::Data(b"C".to_vec())),
                ("acname", USERNAME.into()),
                ("fn", "Jane".into()),
                ("ln", "Doe".into()),
            ]);
            let mut status = dict([("ec", Value::Integer(0.into()))]);
            if !state.verified {
                match state.scenario {
                    Scenario::Plain => {}
                    Scenario::Device => {
                        status.insert(
                            "au".into(),
                            "trustedDeviceSecondaryAuth".into(),
                        );
                    }
                    Scenario::Sms => {
                        status.insert("au".into(), "secondaryAuth".into());
                    }
                    Scenario::AlreadySent => {
                        status.insert("hsc".into(), Value::Integer(409.into()));
                    }
                    Scenario::Step { pet } => {
                        status.insert("au".into(), "repair".into());
                        if pet {
                            let token = dict([("token", "PET".into())]);
                            let tokens = dict([(
                                "com.apple.gs.idms.pet",
                                Value::Dictionary(token),
                            )]);
                            spd.insert("t".into(), Value::Dictionary(tokens));
                        }
                    }
                }
            }
            let mut buffer = Vec::new();
            Value::Dictionary(spd).to_writer_xml(&mut buffer).unwrap();
            let spd = crate::grandslam::srp::tests::encrypt_spd(
                verifier.key(),
                &buffer,
            );
            let m2 = if state.bad_server_proof {
                vec![0; 32]
            } else {
                verifier.proof().to_vec()
            };
            service_response(dict([
                ("M2", Value::Data(m2)),
                ("spd", Value::Data(spd)),
                ("Status", Value::Dictionary(status)),
            ]))
        }
        "apptokens" => {
            let service = crate::grandslam::app_token::tests::SERVICE;
            assert_eq!(text("t"), IDMS_TOKEN);
            assert_eq!(text("u"), ADSID);
            assert_eq!(bytes("c"), b"C");
            let checksum = crate::grandslam::hmac(
                &SESSION_KEY,
                &[b"apptokens", ADSID.as_bytes(), service.as_bytes()],
            );
            assert_eq!(bytes("checksum"), checksum);
            let token = dict([("token", GS_TOKEN.into())]);
            let name = if state.without_token {
                "other"
            } else {
                service
            };
            let tokens = dict([(
                "t",
                Value::Dictionary(dict([(name, Value::Dictionary(token))])),
            )]);
            let mut buffer = Vec::new();
            Value::Dictionary(tokens)
                .to_writer_xml(&mut buffer)
                .unwrap();
            let et = crate::grandslam::app_token::tests::encrypt_tokens(
                &SESSION_KEY,
                &buffer,
            );
            service_response(dict([
                ("et", Value::Data(et)),
                ("Status", apple_error(0, "")),
            ]))
        }
        other => panic!("unexpected operation {other}"),
    }
}

async fn validate_route(
    State(state): State<SharedGsa>,
    headers: axum::http::HeaderMap,
) -> Response {
    check_identity(&headers);
    let mut state = state.lock().unwrap();
    let status = state
        .validate_status
        .map(|status| axum::http::StatusCode::from_u16(status).unwrap())
        .unwrap_or(axum::http::StatusCode::OK);
    if let Some(body) = state.validate_body {
        return (status, body).into_response();
    }
    let code = headers["security-code"].to_str().unwrap();
    if code != CODE {
        return plist(dict([
            ("ec", Value::Integer((-21669).into())),
            ("em", "Incorrect verification code".into()),
        ]));
    }
    state.verified = true;
    let mut response = plist(dict([("ec", Value::Integer(0.into()))]));
    *response.status_mut() = status;
    response
}

async fn extras_route(
    State(state): State<SharedGsa>,
    headers: axum::http::HeaderMap,
) -> Response {
    check_identity(&headers);
    if state.lock().unwrap().failing_extras {
        return "not json".into_response();
    }
    Json(json!({ "trustedPhoneNumbers": [
        { "id": 1, "lastTwoDigits": "42", "pushMode": "sms" },
        { "id": 2, "lastTwoDigits": "07", "pushMode": "sms" },
    ]}))
    .into_response()
}

async fn push_route(
    State(state): State<SharedGsa>,
    headers: axum::http::HeaderMap,
) -> axum::http::StatusCode {
    check_identity(&headers);
    let mut state = state.lock().unwrap();
    if state.failing_push {
        return axum::http::StatusCode::FORBIDDEN;
    }
    state.pushes += 1;
    axum::http::StatusCode::OK
}

async fn sms_route(
    State(state): State<SharedGsa>,
    headers: axum::http::HeaderMap,
    Json(request): Json<Json_>,
) -> axum::http::StatusCode {
    check_identity(&headers);
    let mut state = state.lock().unwrap();
    if let Some(status) = state.failing_sms {
        return axum::http::StatusCode::from_u16(status).unwrap();
    }
    assert_eq!(request["mode"], "sms");
    let id = request["phoneNumber"]["id"].as_u64().unwrap();
    state.sms_sent.push(id as u32);
    axum::http::StatusCode::OK
}

async fn sms_code_route(
    State(state): State<SharedGsa>,
    headers: axum::http::HeaderMap,
    Json(request): Json<Json_>,
) -> Response {
    check_identity(&headers);
    let mut state = state.lock().unwrap();
    if let Some(status) = state.failing_sms {
        let status = axum::http::StatusCode::from_u16(status).unwrap();
        return (status, "not json").into_response();
    }
    if request["securityCode"]["code"] != CODE {
        let error = json!({ "serviceErrors": [{
            "code": "-21669",
            "title": "Incorrect verification code",
            "message": "Try again.",
        }]});
        return (axum::http::StatusCode::BAD_REQUEST, Json(error))
            .into_response();
    }
    state.verified = true;
    axum::http::StatusCode::OK.into_response()
}

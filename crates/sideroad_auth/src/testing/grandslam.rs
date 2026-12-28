//! Fake GrandSlam, for the tests of this crate.

use std::sync::{Arc, Mutex};

use axum::Router;
use axum::extract::{Json, State};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use plist::{Dictionary, Value};
use serde_json::{Value as Json_, json};

use super::{FakeAnisette, MemoryStore, dict, plist, serve};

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

/// Checks that the request names the app signing in, once.
fn check_client_app(headers: &axum::http::HeaderMap) {
    for name in [
        "X-Apple-Client-App-Name",
        "X-Apple-I-Client-Bundle-Id",
        "X-Xcode-Version",
    ] {
        assert_eq!(headers.get_all(name).iter().count(), 1, "{name}");
    }
    assert_eq!(headers["X-Apple-Client-App-Name"], "Xcode");
}

/// Checks the identity token of the two-factor requests.
fn check_identity(headers: &axum::http::HeaderMap) {
    check_client_app(headers);
    let token = headers["X-Apple-Identity-Token"].to_str().unwrap();
    let token = BASE64.decode(token).unwrap();
    assert_eq!(token, format!("{ADSID}:{IDMS_TOKEN}").as_bytes());
}

async fn service_route(
    State(state): State<SharedGsa>,
    headers: axum::http::HeaderMap,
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
    check_client_app(&headers);
    let cpd = request["cpd"].as_dictionary().unwrap();
    assert!(cpd.contains_key("X-Apple-I-MD"));
    assert_eq!(cpd["capp"].as_string(), Some("Xcode"));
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

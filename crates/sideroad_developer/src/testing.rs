//! A fake of the developer services for the tests: v1 resources kept in
//! memory, and the QH65B2 actions that v1 lacks.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use plist::{Dictionary, Value as Plist};
use serde_json::{Value, json};
use sideroad_auth::testing::{FakeAnisette, anisette, dict, plist, serve};
use sideroad_auth::{Adsid, GsToken, Locale};
use x509_certificate::{KeyAlgorithm, X509CertificateBuilder};

use crate::{Session, TeamId};

const TEAM: &str = "FREE000001";
const ADSID: &str = "000123-00-fake";
const GS_TOKEN: &str = "fake-token";

#[derive(Default)]
struct DeveloperState {
    /// Attributes of the resources by id, by type.
    resources: HashMap<String, Vec<(String, Value)>>,
    created: usize,
    page_size: Option<usize>,
    list_requests: usize,
    last_created: Option<Value>,
    last_update: Option<Value>,
    failure: Option<(u16, String)>,
    qh65b2_failure: Option<Dictionary>,
    /// Content of the profiles created, if not the default one.
    profile_content: Option<Option<Vec<u8>>>,
}

type Shared = Arc<Mutex<DeveloperState>>;

pub struct FakeDeveloper {
    pub url: String,
    pub anisette: FakeAnisette,
    state: Shared,
}

impl FakeDeveloper {
    pub async fn start() -> Self {
        let state = Shared::default();
        let router = Router::new()
            .route("/v1/{kind}", post(collection))
            .route("/v1/{kind}/{id}", post(resource).patch(update))
            .route("/QH65B2/{*action}", post(qh65b2))
            .with_state(state.clone());
        Self {
            url: serve(router).await,
            anisette: FakeAnisette::start().await,
            state,
        }
    }

    pub fn session(&self) -> Session {
        Session::new(
            sideroad_auth::http_client().unwrap(),
            Arc::new(anisette(&self.anisette)),
            Locale::default(),
            Adsid(ADSID.to_owned()),
            GsToken(GS_TOKEN.to_owned()),
        )
        .with_url(self.url.clone())
    }

    pub fn team(&self) -> TeamId {
        TeamId(TEAM.to_owned())
    }

    fn state(&self) -> std::sync::MutexGuard<'_, DeveloperState> {
        self.state.lock().unwrap()
    }

    /// Adds a resource of type `kind` with these attributes.
    pub fn insert(&self, kind: &str, attributes: Value) {
        insert(&mut self.state(), kind, attributes);
    }

    /// Adds a resource of type `kind` with this id, such as a capability.
    pub fn insert_with_id(&self, kind: &str, id: &str, attributes: Value) {
        let mut state = self.state();
        let resources = state.resources.entry(kind.to_owned()).or_default();
        resources.push((id.to_owned(), attributes));
    }

    /// Gives this content to the profiles created, or none.
    pub fn set_profile_content(&self, content: Option<Vec<u8>>) {
        self.state().profile_content = Some(content);
    }

    /// Answers lists by pages of `size` resources.
    pub fn set_page_size(&self, size: usize) {
        self.state().page_size = Some(size);
    }

    /// Pages of lists requested.
    pub fn list_requests(&self) -> usize {
        self.state().list_requests
    }

    /// Body of the last creation.
    pub fn last_created(&self) -> Option<Value> {
        self.state().last_created.clone()
    }

    /// Body of the last update.
    pub fn last_update(&self) -> Option<Value> {
        self.state().last_update.clone()
    }

    /// Answers every v1 request with these JSON:API errors.
    pub fn fail_with(&self, errors: Value) {
        self.state().failure = Some((401, errors.to_string()));
    }

    /// Answers every request with this status and body.
    pub fn fail_with_status(&self, status: u16, body: &str) {
        self.state().failure = Some((status, body.to_owned()));
    }

    /// Answers every QH65B2 action with this result code.
    pub fn fail_qh65b2(
        &self,
        code: i64,
        user_string: Option<&str>,
        result_string: Option<&str>,
    ) {
        let mut response = dict([("resultCode", Plist::Integer(code.into()))]);
        for (key, value) in
            [("userString", user_string), ("resultString", result_string)]
        {
            if let Some(value) = value {
                response.insert(key.to_owned(), Plist::String(value.into()));
            }
        }
        self.state().qh65b2_failure = Some(response);
    }
}

fn insert(state: &mut DeveloperState, kind: &str, attributes: Value) -> String {
    state.created += 1;
    let id = format!("{kind}-{}", state.created);
    let resources = state.resources.entry(kind.to_owned()).or_default();
    resources.push((id.clone(), attributes));
    id
}

/// What Apple adds to the attributes it is sent.
fn complete(kind: &str, mut attributes: Value) -> Value {
    let added = match kind {
        "bundleIds" => json!({ "wildcard": false }),
        "devices" => json!({ "status": "ENABLED", "deviceClass": "IPHONE" }),
        "certificates" => {
            let (certificate, _) = X509CertificateBuilder::default()
                .create_with_random_keypair(KeyAlgorithm::Ed25519)
                .unwrap();
            let content = BASE64.encode(certificate.encode_der().unwrap());
            json!({
                "name": "Apple Development: Jane Doe",
                "serialNumber": "1234",
                "certificateContent": content,
            })
        }
        "profiles" => json!({ "profileContent": BASE64.encode("profile") }),
        _ => json!({}),
    };
    for (key, value) in added.as_object().unwrap() {
        attributes[key] = value.clone();
    }
    attributes
}

/// The response of a failure, if one is set, or the account is unknown.
fn failure(state: &DeveloperState, headers: &HeaderMap) -> Option<Response> {
    if let Some((status, body)) = &state.failure {
        let status = StatusCode::from_u16(*status).unwrap();
        return Some((status, body.clone()).into_response());
    }
    let header = |name| headers.get(name).and_then(|v| v.to_str().ok());
    let signed_in = header("X-Apple-I-Identity-Id") == Some(ADSID)
        && header("X-Apple-GS-Token") == Some(GS_TOKEN)
        && header("X-Apple-I-MD").is_some();
    (!signed_in).then(|| StatusCode::UNAUTHORIZED.into_response())
}

fn method(headers: &HeaderMap) -> Option<&str> {
    headers.get("X-HTTP-Method-Override")?.to_str().ok()
}

/// The parameters of a query, such as `teamId=…&limit=1`.
fn parameters(query: &str) -> HashMap<&str, &str> {
    query.split('&').filter_map(|p| p.split_once('=')).collect()
}

async fn collection(
    State(state): State<Shared>,
    Path(kind): Path<String>,
    headers: HeaderMap,
    body: axum::Json<Value>,
) -> Response {
    let mut state = state.lock().unwrap();
    if let Some(response) = failure(&state, &headers) {
        return response;
    }
    if method(&headers) == Some("GET") {
        return list(&mut state, &kind, &body);
    }
    let mut attributes = complete(&kind, body["data"]["attributes"].clone());
    if let ("profiles", Some(content)) = (kind.as_str(), &state.profile_content)
    {
        attributes["profileContent"] = content
            .as_ref()
            .map_or(Value::Null, |c| BASE64.encode(c).into());
    }
    let id = insert(&mut state, &kind, attributes.clone());
    state.last_created = Some(body.0);
    let data = json!({ "id": id, "type": kind, "attributes": attributes });
    (StatusCode::CREATED, axum::Json(json!({ "data": data }))).into_response()
}

fn list(state: &mut DeveloperState, kind: &str, body: &Value) -> Response {
    state.list_requests += 1;
    let query = body["urlEncodedQueryParams"].as_str().unwrap_or_default();
    let parameters = parameters(query);
    let offset: usize = parameters.get("cursor").map_or(0, |cursor| {
        let cursor = BASE64.decode(cursor).unwrap();
        let cursor: Value = serde_json::from_slice(&cursor).unwrap();
        cursor["offset"].as_str().unwrap().parse().unwrap()
    });
    let filter = parameters.get("filter[identifier]");
    let resources: Vec<Value> = state
        .resources
        .get(kind)
        .into_iter()
        .flatten()
        .filter(|(_, attributes)| {
            filter.is_none_or(|filter| {
                let identifier = attributes["identifier"].as_str().unwrap();
                identifier.starts_with(filter)
            })
        })
        .map(|(id, attributes)| {
            json!({ "id": id, "type": kind, "attributes": attributes })
        })
        .collect();
    let size = state.page_size.unwrap_or(usize::MAX);
    let end = offset.saturating_add(size).min(resources.len());
    let mut page = json!({ "data": resources[offset..end] });
    if end < resources.len() {
        let cursor =
            BASE64.encode(json!({ "offset": end.to_string() }).to_string());
        let next = format!("https://x/v1/{kind}?cursor={cursor}&limit={size}");
        page["links"] = json!({ "next": next });
    }
    axum::Json(page).into_response()
}

async fn resource(
    State(state): State<Shared>,
    Path((kind, id)): Path<(String, String)>,
    headers: HeaderMap,
) -> Response {
    let mut state = state.lock().unwrap();
    if let Some(response) = failure(&state, &headers) {
        return response;
    }
    assert_eq!(method(&headers), Some("DELETE"));
    let resources = state.resources.entry(kind).or_default();
    resources.retain(|(other, _)| *other != id);
    StatusCode::NO_CONTENT.into_response()
}

async fn update(
    State(state): State<Shared>,
    headers: HeaderMap,
    body: axum::Json<Value>,
) -> Response {
    let mut state = state.lock().unwrap();
    if let Some(response) = failure(&state, &headers) {
        return response;
    }
    state.last_update = Some(body.0.clone());
    axum::Json(body.0).into_response()
}

fn team(id: &str, name: &str, kind: &str, programs: &[&str]) -> Plist {
    let memberships = programs
        .iter()
        .map(|name| Plist::Dictionary(dict([("name", (*name).into())])))
        .collect();
    Plist::Dictionary(dict([
        ("teamId", id.into()),
        ("name", name.into()),
        ("type", kind.into()),
        ("memberships", Plist::Array(memberships)),
    ]))
}

/// An expiring item and a permanent one, as QH65B2 lists them.
fn expirations(key: &str, value: &str) -> Plist {
    let expiring = dict([
        (key, format!("{value}.expiring").into()),
        (
            "expirationDate",
            Plist::Date(std::time::SystemTime::now().into()),
        ),
    ]);
    let permanent = dict([(key, format!("{value}.permanent").into())]);
    Plist::Array(vec![expiring.into(), permanent.into()])
}

async fn qh65b2(
    State(state): State<Shared>,
    Path(action): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let state = state.lock().unwrap();
    if let Some(response) = failure(&state, &headers) {
        return response;
    }
    if let Some(response) = &state.qh65b2_failure {
        return plist(response.clone());
    }
    let request: Dictionary = plist::from_bytes(&body).unwrap();
    assert!(request.contains_key("requestId"));
    let free = "Xcode Free Provisioning Program";
    let response = match action.as_str() {
        "listTeams.action" => dict([(
            "teams",
            Plist::Array(vec![
                team(TEAM, "Jane Doe", "Individual", &[free]),
                team("PAID000001", "Jane Doe", "Individual", &["Program"]),
                team("COMP000001", "Example Inc.", "Company", &[free]),
            ]),
        )]),
        "ios/listAppIds.action" => {
            assert_eq!(request["teamId"].as_string(), Some(TEAM));
            dict([
                ("appIds", expirations("identifier", "com.example")),
                ("availableQuantity", Plist::Integer(3.into())),
            ])
        }
        "ios/listDevices.action" => {
            dict([("devices", expirations("deviceNumber", "00008030"))])
        }
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    plist(response)
}

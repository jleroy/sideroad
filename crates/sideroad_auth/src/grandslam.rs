//! GrandSlam (`gsa.apple.com`): Apple's sign-in service.

pub(crate) mod app_token;
pub(crate) mod srp;
mod two_factor;

use std::sync::Arc;

use hmac::{Hmac, KeyInit, Mac};
use plist::{Dictionary, Value};
use sha2::Sha256;

use crate::anisette::{self, Anisette, CLIENT_APP_HEADERS, Headers};
use crate::{Adsid, Locale};
pub use two_factor::{Challenge, CodeMethod, PhoneNumber};

const GSA_URL: &str = "https://gsa.apple.com";

/// Path of the requests in plist: sign-in, tokens.
const SERVICE_PATH: &str = "/grandslam/GsService2";

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("The request to Apple failed")]
    Network(#[from] reqwest::Error),
    #[error("The Anisette data couldn't be obtained")]
    Anisette(#[from] anisette::Error),
    #[error("Apple answered with the HTTP status {status}")]
    Http { status: u16 },
    #[error("The response of Apple is invalid: {0}")]
    Parsing(String),
    #[error("Apple refused the request ({code}): {message}")]
    Apple { code: i64, message: String },
    #[error("The server couldn't prove that it's Apple's")]
    ServerProof,
    #[error("Apple asks for a step that Sideroad doesn't support: {0}")]
    UnsupportedStep(String),
}

/// Signs in to Apple Accounts.
#[derive(Clone)]
pub struct GrandSlam {
    http: reqwest::Client,
    anisette: Arc<Anisette>,
    locale: Locale,
    url: String,
}

/// Result of a sign-in step.
pub enum SignIn {
    Done(SignedIn),
    /// Apple asks for a two-factor code.
    NeedsCode(Challenge),
}

/// An account signed in.
pub struct SignedIn {
    pub adsid: Adsid,
    /// Canonical name (`acname`), usually the primary email address,
    /// whatever was typed to sign in.
    pub name: Option<String>,
    pub first_name: String,
    pub last_name: String,
    session: Session,
    grandslam: GrandSlam,
}

/// Secrets of a session, from the `spd` of the sign-in.
#[derive(Clone)]
struct Session {
    adsid: String,
    /// `GsIdmsToken`: identifies the session for the two-factor requests
    /// and the tokens.
    idms_token: String,
    /// `sk`: key of the tokens.
    session_key: Vec<u8>,
    /// `c`: sent back with the token requests.
    cookie: Vec<u8>,
}

impl Session {
    fn from_spd(spd: &Dictionary) -> Result<Self, Error> {
        Ok(Self {
            adsid: string(spd, "adsid")?.to_owned(),
            idms_token: string(spd, "GsIdmsToken")?.to_owned(),
            session_key: data(spd, "sk")?.to_vec(),
            cookie: data(spd, "c")?.to_vec(),
        })
    }
}

impl GrandSlam {
    pub fn new(
        http: reqwest::Client,
        anisette: Arc<Anisette>,
        locale: Locale,
    ) -> Self {
        Self {
            http,
            anisette,
            locale,
            url: GSA_URL.to_owned(),
        }
    }

    #[cfg(test)]
    pub(crate) fn with_url(mut self, url: String) -> Self {
        self.url = url;
        self
    }

    /// `cpd` of the requests: the Anisette headers and some flags.
    fn cpd(&self, headers: &Headers) -> Value {
        let mut cpd: Dictionary = headers
            .machine(&self.locale)
            .into_iter()
            .map(|(name, value)| (name.to_owned(), Value::String(value)))
            .collect();
        for (name, value) in [
            ("bootstrap", "true"),
            ("capp", "Xcode"),
            ("icscrec", "true"),
            ("loc", &self.locale.to_string()),
            ("pbe", "false"),
            ("prkgen", "true"),
            ("svct", "iCloud"),
        ] {
            cpd.insert(name.to_owned(), Value::String(value.to_owned()));
        }
        Value::Dictionary(cpd)
    }

    /// Sends a request in plist and returns its `Response`, after checking
    /// its status.
    async fn post_service(
        &self,
        request: Dictionary,
        headers: &Headers,
    ) -> Result<Dictionary, Error> {
        let header = Dictionary::from_iter([(
            "Version".to_owned(),
            Value::String("1.0.1".to_owned()),
        )]);
        let body = Value::Dictionary(Dictionary::from_iter([
            ("Header".to_owned(), Value::Dictionary(header)),
            ("Request".to_owned(), Value::Dictionary(request)),
        ]));
        let mut buffer = Vec::new();
        // Writing to memory can't fail.
        let _ = body.to_writer_xml(&mut buffer);
        let mut builder = self.http.post(format!("{}{SERVICE_PATH}", self.url));
        for (name, value) in CLIENT_APP_HEADERS {
            builder = builder.header(name, value);
        }
        let response = builder
            .header("Content-Type", "text/x-xml-plist")
            .header("Accept", "*/*")
            .header("Accept-Language", self.locale.language_tag())
            .header("User-Agent", &headers.user_agent)
            .header("X-MMe-Client-Info", headers.auth_kit_client_info())
            .header("X-Xcode-Version", anisette::XCODE_VERSION)
            .body(buffer)
            .send()
            .await?;
        let status = response.status();
        if !status.is_success() {
            return Err(Error::Http {
                status: status.as_u16(),
            });
        }
        let response = dictionary(&response.bytes().await?)?;
        let response = match response.get("Response") {
            Some(Value::Dictionary(response)) => response.clone(),
            _ => return Err(Error::Parsing("no Response".to_owned())),
        };
        check_status(&response)?;
        Ok(response)
    }
}

fn parsing(error: impl ToString) -> Error {
    Error::Parsing(error.to_string())
}

fn dictionary(bytes: &[u8]) -> Result<Dictionary, Error> {
    plist::from_bytes(bytes).map_err(parsing)
}

/// Fails with Apple's error if the `Status` (or the dictionary itself)
/// reports one.
fn check_status(dictionary: &Dictionary) -> Result<(), Error> {
    let status = match dictionary.get("Status") {
        Some(Value::Dictionary(status)) => status,
        _ => dictionary,
    };
    let code = status
        .get("ec")
        .and_then(Value::as_signed_integer)
        .unwrap_or(0);
    if code == 0 {
        return Ok(());
    }
    let message = status
        .get("em")
        .and_then(Value::as_string)
        .unwrap_or_default()
        .to_owned();
    Err(Error::Apple { code, message })
}

fn string<'a>(dictionary: &'a Dictionary, key: &str) -> Result<&'a str, Error> {
    dictionary
        .get(key)
        .and_then(Value::as_string)
        .ok_or_else(|| Error::Parsing(format!("no {key}")))
}

fn data<'a>(dictionary: &'a Dictionary, key: &str) -> Result<&'a [u8], Error> {
    dictionary
        .get(key)
        .and_then(Value::as_data)
        .ok_or_else(|| Error::Parsing(format!("no {key}")))
}

/// HMAC-SHA256 of the parts with `key`.
pub(crate) fn hmac(key: &[u8], parts: &[&[u8]]) -> Vec<u8> {
    // Invariant: HMAC accepts keys of any length.
    let mut mac = <Hmac<Sha256> as KeyInit>::new_from_slice(key)
        .expect("HMAC accepts keys of any length");
    for part in parts {
        mac.update(part);
    }
    mac.finalize().into_bytes().to_vec()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::dict;

    #[test]
    fn checks_the_status() {
        let ok = dict([("Status", Value::Dictionary(dict([])))]);
        assert!(check_status(&ok).is_ok());
        let error = dict([
            ("ec", Value::Integer((-22406).into())),
            ("em", "Incorrect".into()),
        ]);
        let error = check_status(&error).err().unwrap();
        assert!(matches!(
            error,
            Error::Apple { code: -22406, message } if message == "Incorrect"
        ));
        let nested = dict([(
            "Status",
            Value::Dictionary(dict([("ec", Value::Integer((-1).into()))])),
        )]);
        let error = check_status(&nested).err().unwrap();
        assert!(matches!(error, Error::Apple { code: -1, ref message }
                if message.is_empty()));
    }

    #[test]
    fn reads_the_fields() {
        let fields = dict([("a", "x".into()), ("b", Value::Data(vec![1]))]);
        assert_eq!(string(&fields, "a").unwrap(), "x");
        assert_eq!(data(&fields, "b").unwrap(), [1]);
        assert!(matches!(string(&fields, "b"), Err(Error::Parsing(_))));
        assert!(matches!(data(&fields, "a"), Err(Error::Parsing(_))));
        assert!(matches!(dictionary(b"nope"), Err(Error::Parsing(_))));
        assert!(Session::from_spd(&fields).is_err());
    }

    #[test]
    fn computes_hmacs() {
        // RFC 4231, test case 2.
        let mac = hmac(b"Jefe", &[b"what do ya want ", b"for nothing?"]);
        assert_eq!(
            hex::encode(mac),
            "5bdcc146bf60754e6a042426089575c7\
             5a003f089d2739839dec58b964ec3843"
        );
    }
}

#[cfg(test)]
mod flow_tests {
    use super::*;
    use crate::testing::{
        ADSID, CODE, FakeGrandSlam, GS_TOKEN, PASSWORD, Scenario, USERNAME,
    };

    async fn sign_in(server: &FakeGrandSlam) -> Result<SignIn, Error> {
        // Apple ignores the case of the username.
        server
            .grandslam()
            .sign_in(&USERNAME.to_uppercase(), PASSWORD)
            .await
    }

    fn done(step: SignIn) -> SignedIn {
        match step {
            SignIn::Done(account) => account,
            SignIn::NeedsCode(_) => panic!("a code is asked"),
        }
    }

    fn challenge(step: SignIn) -> Challenge {
        match step {
            SignIn::NeedsCode(challenge) => challenge,
            SignIn::Done(_) => panic!("signed in without a code"),
        }
    }

    fn assert_wrong_code(error: Error) {
        assert!(
            matches!(error, Error::Apple { code: -21669, .. }),
            "{error}"
        );
    }

    #[tokio::test]
    async fn signs_in_and_gets_the_token() {
        for protocol in ["s2k", "s2k_fo"] {
            let server = FakeGrandSlam::start(Scenario::Plain).await;
            server.set(|s| s.protocol = protocol);
            let account = done(sign_in(&server).await.unwrap());
            assert_eq!(account.adsid.0, ADSID);
            assert_eq!(account.name.as_deref(), Some(USERNAME));
            assert_eq!(account.first_name, "Jane");
            assert_eq!(account.last_name, "Doe");
            assert_eq!(account.gs_token().await.unwrap().0, GS_TOKEN);
        }
    }

    #[tokio::test]
    async fn reports_a_wrong_password() {
        let server = FakeGrandSlam::start(Scenario::Plain).await;
        let error = server.grandslam().sign_in(USERNAME, "wrong").await;
        let error = error.err().unwrap();
        assert!(matches!(error, Error::Apple { code: -22406, .. }));
    }

    #[tokio::test]
    async fn reports_invalid_responses() {
        let server = FakeGrandSlam::start(Scenario::Plain).await;
        server.set(|s| s.http_status = Some(503));
        let error = sign_in(&server).await.err().unwrap();
        assert!(matches!(error, Error::Http { status: 503 }));

        server.set(|s| {
            s.http_status = None;
            s.without_response = true;
        });
        let error = sign_in(&server).await.err().unwrap();
        assert!(matches!(error, Error::Parsing(_)));

        server.set(|s| {
            s.without_response = false;
            s.without_iterations = true;
        });
        let error = sign_in(&server).await.err().unwrap();
        assert!(matches!(error, Error::Parsing(_)));
    }

    #[tokio::test]
    async fn refuses_a_server_without_the_proof() {
        let server = FakeGrandSlam::start(Scenario::Plain).await;
        server.set(|s| s.bad_server_proof = true);
        let error = sign_in(&server).await.err().unwrap();
        assert!(matches!(error, Error::ServerProof));

        server.set(|s| {
            s.bad_server_proof = false;
            s.zero_b = true;
        });
        let error = sign_in(&server).await.err().unwrap();
        assert!(matches!(error, Error::ServerProof));
    }

    #[tokio::test]
    async fn reports_a_missing_token() {
        let server = FakeGrandSlam::start(Scenario::Plain).await;
        server.set(|s| s.without_token = true);
        let account = done(sign_in(&server).await.unwrap());
        let error = account.gs_token().await.err().unwrap();
        assert!(matches!(error, Error::Parsing(_)));
    }

    #[tokio::test]
    async fn checks_a_code_sent_to_the_devices() {
        let server = FakeGrandSlam::start(Scenario::Device).await;
        let challenge = challenge(sign_in(&server).await.unwrap());
        assert_eq!(challenge.method, CodeMethod::Device);
        assert_eq!(server.get(|s| s.pushes), 1);
        let numbers = &challenge.phone_numbers;
        assert_eq!(numbers.len(), 2);
        assert_eq!(
            numbers[1],
            PhoneNumber {
                id: 2,
                last_digits: "07".to_owned(),
            }
        );

        assert_wrong_code(challenge.submit("000000").await.err().unwrap());
        // The same challenge takes another code.
        let account = done(challenge.submit(CODE).await.unwrap());
        assert_eq!(account.adsid.0, ADSID);
    }

    #[tokio::test]
    async fn checks_a_code_sent_by_sms_on_request() {
        let server = FakeGrandSlam::start(Scenario::Device).await;
        let mut challenge = challenge(sign_in(&server).await.unwrap());
        challenge.send_sms(2).await.unwrap();
        assert_eq!(challenge.method, CodeMethod::Sms { phone_id: 2 });
        assert_eq!(server.get(|s| s.sms_sent.clone()), [2]);

        let error = challenge.submit("000000").await.err().unwrap();
        assert!(matches!(
            &error,
            Error::Apple { message, .. } if message.contains("Try again.")
        ));
        assert_wrong_code(error);
        done(challenge.submit(CODE).await.unwrap());
    }

    #[tokio::test]
    async fn sends_an_sms_without_trusted_devices() {
        let server = FakeGrandSlam::start(Scenario::Sms).await;
        let challenge = challenge(sign_in(&server).await.unwrap());
        assert_eq!(challenge.method, CodeMethod::Sms { phone_id: 1 });
        assert_eq!(
            server.get(|s| (s.pushes, s.sms_sent.clone())),
            (0, vec![1])
        );
        done(challenge.submit(CODE).await.unwrap());
    }

    #[tokio::test]
    async fn tries_the_first_number_without_the_list() {
        let server = FakeGrandSlam::start(Scenario::Sms).await;
        server.set(|s| s.failing_extras = true);
        let challenge = challenge(sign_in(&server).await.unwrap());
        assert!(challenge.phone_numbers.is_empty());
        assert_eq!(challenge.method, CodeMethod::Sms { phone_id: 1 });
    }

    #[tokio::test]
    async fn waits_for_a_code_already_sent() {
        let server = FakeGrandSlam::start(Scenario::AlreadySent).await;
        let challenge = challenge(sign_in(&server).await.unwrap());
        assert_eq!(challenge.method, CodeMethod::Device);
        assert_eq!(server.get(|s| s.pushes), 0);
        done(challenge.submit(CODE).await.unwrap());
    }

    #[tokio::test]
    async fn handles_other_steps() {
        let server = FakeGrandSlam::start(Scenario::Step { pet: false }).await;
        let error = sign_in(&server).await.err().unwrap();
        assert!(matches!(error, Error::UnsupportedStep(s) if s == "repair"));

        let server = FakeGrandSlam::start(Scenario::Step { pet: true }).await;
        done(sign_in(&server).await.unwrap());
    }

    #[tokio::test]
    async fn reports_failed_two_factor_requests() {
        let server = FakeGrandSlam::start(Scenario::Device).await;
        server.set(|s| s.failing_push = true);
        let error = sign_in(&server).await.err().unwrap();
        assert!(matches!(error, Error::Http { status: 403 }));

        server.set(|s| {
            s.failing_push = false;
            s.failing_sms = Some(500);
        });
        let mut challenge = challenge(sign_in(&server).await.unwrap());
        let error = challenge.send_sms(1).await.err().unwrap();
        assert!(matches!(error, Error::Http { status: 500 }));
        challenge.method = CodeMethod::Sms { phone_id: 1 };
        let error = challenge.submit(CODE).await.err().unwrap();
        assert!(matches!(error, Error::Http { status: 500 }));
    }

    #[tokio::test]
    async fn reports_failed_code_checks() {
        let server = FakeGrandSlam::start(Scenario::Device).await;
        let challenge = challenge(sign_in(&server).await.unwrap());
        // Apple's servers are sometimes unavailable during the check.
        server.set(|s| {
            s.validate_status = Some(503);
            s.validate_body = Some("Service Unavailable");
        });
        let error = challenge.submit(CODE).await.err().unwrap();
        assert!(matches!(error, Error::Http { status: 503 }));

        server.set(|s| s.validate_body = None);
        let error = challenge.submit(CODE).await.err().unwrap();
        assert!(matches!(error, Error::Http { status: 503 }));

        server.set(|s| {
            s.validate_status = None;
            s.validate_body = Some("not a plist");
        });
        let error = challenge.submit(CODE).await.err().unwrap();
        assert!(matches!(error, Error::Parsing(_)));
    }

    #[tokio::test]
    async fn reports_the_errors_of_anisette() {
        let server = FakeGrandSlam::start(Scenario::Plain).await;
        server.anisette.fail_headers("down");
        let error = sign_in(&server).await.err().unwrap();
        assert!(matches!(error, Error::Anisette(_)));
    }
}

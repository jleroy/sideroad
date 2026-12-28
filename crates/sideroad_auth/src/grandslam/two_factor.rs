//! Two-factor codes, sent to the trusted devices or by SMS.

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use serde::{Deserialize, Serialize};

use super::{
    CLIENT_APP_HEADERS, Error, GrandSlam, Session, SignIn, check_status,
    dictionary,
};

/// Where Apple sent the code.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CodeMethod {
    /// To the trusted devices of the account.
    Device,
    /// By SMS to this trusted phone number.
    Sms { phone_id: u32 },
}

/// A trusted phone number of the account.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PhoneNumber {
    pub id: u32,
    /// The last two digits, to tell the numbers apart.
    pub last_digits: String,
}

/// A sign-in waiting for a two-factor code. A wrong code can be submitted
/// again.
pub struct Challenge {
    pub method: CodeMethod,
    pub phone_numbers: Vec<PhoneNumber>,
    grandslam: GrandSlam,
    username: String,
    password: String,
    session: Session,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PhoneRequest<'a> {
    phone_number: PhoneId,
    mode: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    security_code: Option<SecurityCode<'a>>,
}

#[derive(Serialize)]
struct PhoneId {
    id: u32,
}

#[derive(Serialize)]
struct SecurityCode<'a> {
    code: &'a str,
}

impl<'a> PhoneRequest<'a> {
    fn new(phone_id: u32, code: Option<&'a str>) -> Self {
        Self {
            phone_number: PhoneId { id: phone_id },
            mode: "sms",
            security_code: code.map(|code| SecurityCode { code }),
        }
    }
}

/// Content type of the two-factor requests.
#[derive(Clone, Copy)]
enum Format {
    Plist,
    Json,
}

impl Challenge {
    /// Waits for a code sent to the trusted devices, after sending it if
    /// `push`.
    pub(super) async fn by_device(
        grandslam: &GrandSlam,
        username: &str,
        password: &str,
        session: Session,
        push: bool,
    ) -> Result<Self, Error> {
        let mut challenge = Self {
            method: CodeMethod::Device,
            phone_numbers: Vec::new(),
            grandslam: grandslam.clone(),
            username: username.to_owned(),
            password: password.to_owned(),
            session,
        };
        if push {
            let response = challenge
                .request(
                    reqwest::Method::GET,
                    "/auth/verify/trusteddevice",
                    Format::Plist,
                )
                .await?
                .send()
                .await?;
            success(&response)?;
        }
        // Only to offer an SMS: the code may come without it.
        challenge.phone_numbers =
            challenge.trusted_phone_numbers().await.unwrap_or_default();
        Ok(challenge)
    }

    /// Sends a code by SMS to the first trusted phone number: the account
    /// has no trusted device.
    pub(super) async fn by_sms(
        grandslam: &GrandSlam,
        username: &str,
        password: &str,
        session: Session,
    ) -> Result<Self, Error> {
        let mut challenge =
            Self::by_device(grandslam, username, password, session, false)
                .await?;
        // Apple numbers the phone numbers from 1: try the first one even if
        // the list couldn't be read.
        let phone_id = challenge
            .phone_numbers
            .first()
            .map_or(1, |number| number.id);
        challenge.send_sms(phone_id).await?;
        Ok(challenge)
    }

    /// Sends a new code by SMS to this trusted phone number.
    pub async fn send_sms(&mut self, phone_id: u32) -> Result<(), Error> {
        let response = self
            .request(reqwest::Method::PUT, "/auth/verify/phone", Format::Json)
            .await?
            .json(&PhoneRequest::new(phone_id, None))
            .send()
            .await?;
        success(&response)?;
        self.method = CodeMethod::Sms { phone_id };
        Ok(())
    }

    /// Checks the code, then signs in again: Apple then trusts this
    /// machine.
    pub async fn submit(&self, code: &str) -> Result<SignIn, Error> {
        match self.method {
            CodeMethod::Device => self.check_device_code(code).await?,
            CodeMethod::Sms { phone_id } => {
                self.check_sms_code(phone_id, code).await?
            }
        }
        self.grandslam.sign_in(&self.username, &self.password).await
    }

    async fn check_device_code(&self, code: &str) -> Result<(), Error> {
        let path = "/grandslam/GsService2/validate";
        let response = self
            .request(reqwest::Method::GET, path, Format::Plist)
            .await?
            .header("security-code", code)
            .send()
            .await?;
        let status = response.status();
        let body = dictionary(&response.bytes().await?);
        match body {
            Ok(body) => check_status(&body)?,
            Err(_) if !status.is_success() => {}
            Err(error) => return Err(error),
        }
        if !status.is_success() {
            return Err(Error::Http {
                status: status.as_u16(),
            });
        }
        Ok(())
    }

    async fn check_sms_code(
        &self,
        phone_id: u32,
        code: &str,
    ) -> Result<(), Error> {
        let path = "/auth/verify/phone/securitycode";
        let response = self
            .request(reqwest::Method::POST, path, Format::Json)
            .await?
            .json(&PhoneRequest::new(phone_id, Some(code)))
            .send()
            .await?;
        let status = response.status();
        if status.is_success() {
            return Ok(());
        }
        let body = response.json::<serde_json::Value>().await.ok();
        Err(body
            .as_ref()
            .and_then(service_error)
            .unwrap_or(Error::Http {
                status: status.as_u16(),
            }))
    }

    async fn trusted_phone_numbers(&self) -> Result<Vec<PhoneNumber>, Error> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Extras {
            #[serde(default)]
            trusted_phone_numbers: Vec<Number>,
        }

        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Number {
            id: u32,
            #[serde(default)]
            last_two_digits: String,
        }

        let extras: Extras = self
            .request(reqwest::Method::GET, "/auth", Format::Json)
            .await?
            .send()
            .await?
            .json()
            .await?;
        Ok(extras
            .trusted_phone_numbers
            .into_iter()
            .map(|number| PhoneNumber {
                id: number.id,
                last_digits: number.last_two_digits,
            })
            .collect())
    }

    /// A request with the headers of the session and of the machine.
    async fn request(
        &self,
        method: reqwest::Method,
        path: &str,
        format: Format,
    ) -> Result<reqwest::RequestBuilder, Error> {
        let grandslam = &self.grandslam;
        let headers = grandslam.anisette.headers().await?;
        let content_type = match format {
            Format::Plist => "text/x-xml-plist",
            Format::Json => "application/json",
        };
        let identity =
            format!("{}:{}", self.session.adsid, self.session.idms_token);
        let mut builder = grandslam
            .http
            .request(method, format!("{}{path}", grandslam.url));
        for (name, value) in headers.xcode(&grandslam.locale) {
            builder = builder.header(name, value);
        }
        for (name, value) in CLIENT_APP_HEADERS {
            builder = builder.header(name, value);
        }
        Ok(builder
            .header("Content-Type", content_type)
            .header("Accept", content_type)
            .header("User-Agent", &headers.user_agent)
            .header("Accept-Language", grandslam.locale.language_tag())
            .header("X-Apple-Identity-Token", BASE64.encode(identity))
            .header("Loc", grandslam.locale.to_string()))
    }
}

fn success(response: &reqwest::Response) -> Result<(), Error> {
    let status = response.status();
    if status.is_success() {
        Ok(())
    } else {
        Err(Error::Http {
            status: status.as_u16(),
        })
    }
}

/// The first of Apple's `serviceErrors`, such as `{"code": "-21669",
/// "title": "Incorrect verification code", "message": "Try entering your
/// verification code again."}`, with the title and the message.
fn service_error(response: &serde_json::Value) -> Option<Error> {
    let error = response.get("serviceErrors")?.get(0)?;
    let code = error
        .get("code")
        .and_then(|code| code.as_str()?.parse().ok())
        .unwrap_or(0);
    let message = ["title", "message"]
        .iter()
        .filter_map(|key| error.get(key)?.as_str())
        .filter(|text| !text.is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    Some(Error::Apple { code, message })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn reads_the_service_errors() {
        let response = json!({ "serviceErrors": [{
            "code": "-21669",
            "title": "Incorrect verification code",
            "message": "Try again.",
        }]});
        let error = service_error(&response).unwrap();
        assert!(matches!(
            error,
            Error::Apple { code: -21669, message }
                if message == "Incorrect verification code\nTry again."
        ));
        let error = service_error(&json!({ "serviceErrors": [{}] })).unwrap();
        assert!(matches!(error, Error::Apple { code: 0, .. }));
        assert!(service_error(&json!({})).is_none());
    }

    #[test]
    fn writes_the_phone_requests() {
        let request = serde_json::to_value(PhoneRequest::new(2, None)).unwrap();
        assert_eq!(
            request,
            json!({ "phoneNumber": { "id": 2 }, "mode": "sms" })
        );
        let request = PhoneRequest::new(2, Some("123456"));
        assert_eq!(
            serde_json::to_value(request).unwrap()["securityCode"]["code"],
            "123456"
        );
    }
}

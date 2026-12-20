use reqwest::header::HeaderName;
use std::sync::Arc;

use plist::{Dictionary, Value};
use reqwest::Client;
use reqwest::header::HeaderMap;
use reqwest::header::HeaderValue;
use sideroad_auth::Anisette;
use uuid::Uuid;

use crate::Error;

use crate::developer::qh::QHResponseMeta;
use crate::developer::v1::V1ErrorResponse;

pub struct DeveloperSession {
    anisette: Arc<Anisette>,
    client: Client,
    adsid: String,
    gs_token: String,
}

impl DeveloperSession {
    /// Opens a session without testing it: its first request tells whether
    /// it's valid.
    pub fn new_unchecked(
        adsid: String,
        gs_token: String,
        anisette: Arc<Anisette>,
    ) -> Result<Self, Error> {
        Ok(Self {
            anisette,
            client: crate::client()?,
            adsid,
            gs_token,
        })
    }

    /// Opens a session and tests it by listing the teams.
    pub async fn new_with_anisette(
        adsid: String,
        gs_token: String,
        anisette: Arc<Anisette>,
    ) -> Result<Self, Error> {
        let session = Self::new_unchecked(adsid, gs_token, anisette)?;
        session.qh_list_teams().await?;
        Ok(session)
    }

    pub fn adsid(&self) -> &String {
        &self.adsid
    }
}

impl DeveloperSession {
    pub async fn qh_send_request(
        &self,
        url: &str,
        body: Option<Dictionary>,
    ) -> Result<Dictionary, Error> {
        let mut headers = HeaderMap::new();
        headers.insert(
            "Content-Type",
            HeaderValue::from_static("text/x-xml-plist"),
        );
        headers.insert("Accept", HeaderValue::from_static("text/x-xml-plist"));
        self.insert_identity_headers(&mut headers).await;
        self.insert_anisette_headers(&mut headers).await?;

        let mut body = body.unwrap_or_default();
        body.insert(
            "requestId".into(),
            Value::String(Uuid::new_v4().to_string().to_uppercase()),
        );

        let request_builder = self.client.post(url).headers(headers);

        let mut buffer = Vec::new();
        plist::to_writer_xml(&mut buffer, &body)?;

        log::debug!("QH Request to {}: {:?}", url, body);

        let response = request_builder.body(buffer).send().await?;
        let response_bytes = response.bytes().await?;
        let response_dict: Dictionary = plist::from_bytes(&response_bytes)?;

        log::debug!("QH Response from {}: {:?}", url, response_dict);

        let response_meta: QHResponseMeta =
            plist::from_value(&Value::Dictionary(response_dict.clone()))?;

        if response_meta.result_code.as_signed().unwrap_or(0) != 0 {
            return Err(response_meta.to_error(url.to_string()));
        }

        Ok(response_dict)
    }

    pub async fn v1_send_request(
        &self,
        url: &str,
        body: Option<serde_json::Value>,
        request_type: Option<RequestType>,
    ) -> Result<serde_json::Value, Error> {
        let mut headers = HeaderMap::new();
        headers.insert(
            "Content-Type",
            HeaderValue::from_static("application/vnd.api+json"),
        );
        headers.insert(
            "Accept",
            HeaderValue::from_static("application/json, text/plain, */*"),
        );
        headers.insert(
            "X-Requested-With",
            HeaderValue::from_static("XMLHttpRequest"),
        );
        self.insert_identity_headers(&mut headers).await;
        match request_type {
            Some(RequestType::Get) => {
                headers.insert(
                    "X-HTTP-Method-Override",
                    HeaderValue::from_static("GET"),
                );
            }
            Some(RequestType::Delete) => {
                headers.insert(
                    "X-HTTP-Method-Override",
                    HeaderValue::from_static("DELETE"),
                );
            }
            _ => {}
        }
        self.insert_anisette_headers(&mut headers).await?;

        let mut request_builder = match request_type {
            Some(RequestType::Patch) => {
                self.client.patch(url).headers(headers.clone())
            }
            Some(RequestType::Post) | _ if body.is_some() => {
                self.client.post(url).headers(headers.clone())
            }
            _ => self.client.get(url).headers(headers.clone()),
        };

        log::debug!("V1 Request to {}: {:?}", url, &body);

        if let Some(body) = body {
            request_builder = request_builder.json(&body);
        }

        let response = request_builder.send().await?;
        let response_text = response.text().await?;

        log::debug!("V1 Response from {}: {}", url, response_text);

        // DELETE answers with an empty body.
        if response_text.is_empty() {
            return Ok(serde_json::Value::Null);
        }

        let response_json: serde_json::Value =
            serde_json::from_str(&response_text)?;

        if let Ok(errors) =
            serde_json::from_value::<V1ErrorResponse>(response_json.clone())
        {
            return Err(errors.errors[0].to_error(url.to_string()));
        }

        Ok(response_json)
    }

    // TODO: this can be deduplicated as well, for reuse in `fn build_2fa_headers`
    async fn insert_identity_headers(&self, headers: &mut HeaderMap) {
        headers.insert(
            "Accept-Language",
            HeaderValue::from_str(&crate::locale::language_tag()).unwrap(),
        );
        headers.insert("User-Agent", HeaderValue::from_static("Xcode"));
        headers.insert(
            "X-Apple-I-Identity-Id",
            HeaderValue::from_str(&self.adsid).unwrap(),
        );
        headers.insert(
            "X-Apple-GS-Token",
            HeaderValue::from_str(&self.gs_token).unwrap(),
        );
    }

    async fn insert_anisette_headers(
        &self,
        headers: &mut HeaderMap,
    ) -> Result<(), Error> {
        let anisette = self.anisette.headers().await?;
        let locale = sideroad_auth::Locale::new(&crate::locale::locale())
            .unwrap_or_default();
        for (name, value) in anisette.xcode(&locale) {
            let name = HeaderName::from_bytes(name.as_bytes())
                .map_err(|_| Error::DeveloperSessionRequestFailed)?;
            let value = HeaderValue::from_str(&value)
                .map_err(|_| Error::DeveloperSessionRequestFailed)?;
            headers.insert(name, value);
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RequestType {
    Get,
    Post,
    Patch,
    Delete,
}

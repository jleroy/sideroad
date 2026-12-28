//! Requests to the v1 API: JSON:API resources, sent as Xcode does through
//! a proxy that takes the team and the query in the body.

mod qh65b2;

use reqwest::Method;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::{Session, TeamId};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("The request to Apple failed")]
    Network(#[from] reqwest::Error),
    #[error("The Anisette data couldn't be obtained")]
    Anisette(#[from] sideroad_auth::anisette::Error),
    #[error("Apple answered with the HTTP status {status}")]
    Http { status: u16 },
    #[error("The response of Apple is invalid: {0}")]
    Parsing(String),
    #[error("Apple refused the request ({code}): {message}")]
    Apple { code: i64, message: String },
    /// The session of the account has expired, as when its Anisette
    /// identity changed: the account must sign in again.
    #[error("The session of the account has expired")]
    SessionExpired,
}

fn parsing(error: impl ToString) -> Error {
    Error::Parsing(error.to_string())
}

/// Most pages read from one list: a guard against a cursor that never
/// ends.
const MAX_PAGES: usize = 50;

/// A JSON:API resource.
#[derive(Deserialize)]
pub(crate) struct Resource<A> {
    pub id: String,
    pub attributes: A,
}

#[derive(Deserialize)]
struct Page<A> {
    data: Vec<Resource<A>>,
    #[serde(default)]
    links: Links,
}

#[derive(Default, Deserialize)]
struct Links {
    next: Option<String>,
}

#[derive(Deserialize)]
struct One<A> {
    data: Resource<A>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Errors {
    errors: Vec<ErrorDetail>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ErrorDetail {
    /// Missing from some errors, such as `FORBIDDEN_ERROR`.
    #[serde(default)]
    result_code: i64,
    #[serde(default)]
    status: String,
    #[serde(default)]
    code: String,
    detail: Option<String>,
    title: Option<String>,
}

/// The `cursor` of the next page, as written in its link.
fn next_cursor(next: &str) -> Option<&str> {
    let query = next.split_once('?')?.1;
    query
        .split('&')
        .find_map(|parameter| parameter.strip_prefix("cursor="))
}

impl Session {
    /// A request with the headers of the account and of the machine.
    pub(crate) async fn request(
        &self,
        method: Method,
        path: &str,
    ) -> Result<reqwest::RequestBuilder, Error> {
        let headers = self.anisette.headers().await?;
        let mut builder =
            self.http.request(method, format!("{}{path}", self.url));
        for (name, value) in headers.xcode(&self.locale) {
            builder = builder.header(name, value);
        }
        Ok(builder
            .header("Accept-Language", self.locale.language_tag())
            .header("User-Agent", "Xcode")
            .header("X-Apple-I-Identity-Id", &self.adsid.0)
            .header("X-Apple-GS-Token", &self.gs_token.0))
    }

    /// Sends a v1 request. `method` is the method of the resource: reading
    /// and deleting go through a POST that names it.
    async fn v1(
        &self,
        method: Method,
        path: &str,
        body: Value,
    ) -> Result<Value, Error> {
        let (sent, overridden) = match method {
            Method::GET | Method::DELETE => (Method::POST, Some(method)),
            method => (method, None),
        };
        let mut builder = self
            .request(sent, &format!("/v1/{path}"))
            .await?
            .header("Content-Type", "application/vnd.api+json")
            .header("Accept", "application/json, text/plain, */*")
            .header("X-Requested-With", "XMLHttpRequest");
        if let Some(method) = overridden {
            builder = builder.header("X-HTTP-Method-Override", method.as_str());
        }
        let response = builder.json(&body).send().await?;
        let status = response.status();
        let text = response.text().await?;
        let value = match text.is_empty() {
            // Deleting answers with an empty body.
            true => Value::Null,
            false => serde_json::from_str(&text).map_err(parsing)?,
        };
        if let Ok(errors) = serde_json::from_value::<Errors>(value.clone())
            && let Some(error) = errors.errors.into_iter().next()
        {
            // Unlike QH65B2, v1 gives no result code for an expired session.
            if error.status == "401" && error.code == "NOT_AUTHORIZED" {
                return Err(Error::SessionExpired);
            }
            return Err(Error::Apple {
                code: error.result_code,
                message: error.detail.or(error.title).unwrap_or_default(),
            });
        }
        if !status.is_success() {
            return Err(Error::Http {
                status: status.as_u16(),
            });
        }
        Ok(value)
    }

    /// Reads every page of a list. `query` is the query of the first page,
    /// such as `teamId=…&limit=200`.
    pub(crate) async fn list<A: DeserializeOwned>(
        &self,
        team: &TeamId,
        path: &str,
        query: &str,
    ) -> Result<Vec<Resource<A>>, Error> {
        let mut resources = Vec::new();
        let mut cursor: Option<String> = None;
        for _ in 0..MAX_PAGES {
            let query = match &cursor {
                Some(cursor) => format!("{query}&cursor={cursor}"),
                None => query.to_owned(),
            };
            let body =
                json!({ "teamId": team.0, "urlEncodedQueryParams": query });
            let value = self.v1(Method::GET, path, body).await?;
            let page: Page<A> =
                serde_json::from_value(value).map_err(parsing)?;
            resources.extend(page.data);
            cursor = page
                .links
                .next
                .as_deref()
                .and_then(next_cursor)
                .map(str::to_owned);
            if cursor.is_none() {
                return Ok(resources);
            }
        }
        Err(Error::Parsing(format!(
            "{path} has more than {MAX_PAGES} pages"
        )))
    }

    /// Creates a resource from its `data`.
    pub(crate) async fn create<A: DeserializeOwned>(
        &self,
        path: &str,
        data: Value,
    ) -> Result<Resource<A>, Error> {
        let value =
            self.v1(Method::POST, path, json!({ "data": data })).await?;
        let one: One<A> = serde_json::from_value(value).map_err(parsing)?;
        Ok(one.data)
    }

    /// Changes the resource at `path`, such as `bundleIds/<id>`.
    pub(crate) async fn update(
        &self,
        path: &str,
        data: Value,
    ) -> Result<(), Error> {
        self.v1(Method::PATCH, path, json!({ "data": data }))
            .await?;
        Ok(())
    }

    /// Deletes the resource at `path`, such as `bundleIds/<id>`.
    pub(crate) async fn delete(
        &self,
        team: &TeamId,
        path: &str,
    ) -> Result<(), Error> {
        self.v1(Method::DELETE, path, json!({ "teamId": team.0 }))
            .await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::FakeDeveloper;

    #[test]
    fn reads_the_cursor_of_the_next_page() {
        let next = "https://developerservices2.apple.com:443/services/v1/\
                    bundleIds?cursor=eyJvZmZzZXQiOiIxIn0&limit=1";
        assert_eq!(next_cursor(next), Some("eyJvZmZzZXQiOiIxIn0"));
        assert_eq!(next_cursor("https://example.com/?limit=1"), None);
        assert_eq!(next_cursor("https://example.com/"), None);
    }

    #[tokio::test]
    async fn stops_after_too_many_pages() {
        let server = FakeDeveloper::start().await;
        server.set_page_size(1);
        for _ in 0..=MAX_PAGES {
            server.insert("devices", json!({}));
        }
        let team = server.team();
        let error = server.session().list::<Value>(&team, "devices", "").await;
        assert!(matches!(error, Err(Error::Parsing(_))));
        assert_eq!(server.list_requests(), MAX_PAGES);
    }

    #[tokio::test]
    async fn reports_the_errors_of_apple() {
        let server = FakeDeveloper::start().await;
        server.fail_with(json!({ "errors": [{
            "id": "1", "status": "409", "code": "ENTITY_ERROR",
            "resultCode": 9401, "detail": "An attribute value is invalid.",
        }]}));
        let error = server.session().delete(&server.team(), "x/1").await;
        assert!(matches!(
            error,
            Err(Error::Apple { code: 9401, message })
                if message == "An attribute value is invalid."
        ));

        // As Apple answers when the session has expired.
        server.fail_with(json!({ "errors": [{
            "id": "1", "status": "401", "code": "NOT_AUTHORIZED",
            "title": "Authentication failed",
            "detail": "Your session has expired. Please log in.",
        }]}));
        let error = server.session().delete(&server.team(), "x/1").await;
        assert!(matches!(error, Err(Error::SessionExpired)));

        // Some errors have neither a result code nor a detail.
        server.fail_with(json!({ "errors": [{ "title": "Forbidden" }]}));
        let error = server.session().delete(&server.team(), "x/1").await;
        assert!(matches!(
            error,
            Err(Error::Apple { code: 0, message }) if message == "Forbidden"
        ));
    }

    #[tokio::test]
    async fn reports_http_errors_and_invalid_responses() {
        let server = FakeDeveloper::start().await;
        server.fail_with_status(503, "");
        let error = server.session().delete(&server.team(), "x/1").await;
        assert!(matches!(error, Err(Error::Http { status: 503 })));

        server.fail_with_status(200, "not json");
        let error = server.session().delete(&server.team(), "x/1").await;
        assert!(matches!(error, Err(Error::Parsing(_))));
    }

    #[tokio::test]
    async fn reports_the_errors_of_anisette() {
        let server = FakeDeveloper::start().await;
        server.anisette.fail_headers("down");
        let error = server.session().delete(&server.team(), "x/1").await;
        assert!(matches!(error, Err(Error::Anisette(_))));
    }
}

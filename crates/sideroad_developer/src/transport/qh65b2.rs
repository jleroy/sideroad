//! Requests to the old QH65B2 API, in plist: only for what v1 doesn't give.

use plist::{Dictionary, Value};
use reqwest::Method;
use serde::de::DeserializeOwned;

use super::{Error, parsing};
use crate::{Session, TeamId};

impl Session {
    /// Sends `action`, such as `ios/listAppIds.action`, for `team` if given.
    pub(crate) async fn qh65b2<T: DeserializeOwned>(
        &self,
        action: &str,
        team: Option<&TeamId>,
    ) -> Result<T, Error> {
        let mut body = Dictionary::new();
        if let Some(team) = team {
            body.insert("teamId".to_owned(), Value::String(team.0.clone()));
        }
        let request_id = uuid::Uuid::new_v4().to_string().to_uppercase();
        body.insert("requestId".to_owned(), Value::String(request_id));
        let mut buffer = Vec::new();
        // Writing to memory can't fail.
        let _ = Value::Dictionary(body).to_writer_xml(&mut buffer);
        let response = self
            .request(Method::POST, &format!("/QH65B2/{action}"))
            .await?
            .header("Content-Type", "text/x-xml-plist")
            .header("Accept", "text/x-xml-plist")
            .body(buffer)
            .send()
            .await?;
        let status = response.status();
        let bytes = response.bytes().await?;
        let response: Dictionary = match plist::from_bytes(&bytes) {
            Ok(response) => response,
            Err(_) if !status.is_success() => {
                return Err(Error::Http {
                    status: status.as_u16(),
                });
            }
            Err(error) => return Err(parsing(error)),
        };
        let code = response
            .get("resultCode")
            .and_then(Value::as_signed_integer)
            .unwrap_or(0);
        // Apple's answer when the session has expired.
        if code == 1100 {
            return Err(Error::SessionExpired);
        }
        if code != 0 {
            let message = ["userString", "resultString"]
                .iter()
                .find_map(|key| response.get(key)?.as_string())
                .unwrap_or_default()
                .to_owned();
            return Err(Error::Apple { code, message });
        }
        plist::from_value(&Value::Dictionary(response)).map_err(parsing)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::FakeDeveloper;

    #[derive(serde::Deserialize)]
    struct Empty {}

    #[tokio::test]
    async fn reports_the_errors_of_apple() {
        let server = FakeDeveloper::start().await;
        let session = server.session();
        server.fail_qh65b2(8, Some("Invalid team"), None);
        let error = session.qh65b2::<Empty>("listTeams.action", None);
        assert!(matches!(
            error.await,
            Err(Error::Apple { code: 8, message }) if message == "Invalid team"
        ));

        server.fail_qh65b2(9, None, Some("Other"));
        let error = session.qh65b2::<Empty>("listTeams.action", None);
        assert!(matches!(
            error.await,
            Err(Error::Apple { code: 9, message }) if message == "Other"
        ));

        server.fail_qh65b2(1100, Some("Your session has expired."), None);
        let error = session.qh65b2::<Empty>("listTeams.action", None);
        assert!(matches!(error.await, Err(Error::SessionExpired)));
    }

    #[tokio::test]
    async fn reports_http_errors_and_invalid_responses() {
        let server = FakeDeveloper::start().await;
        let session = server.session();
        server.fail_with_status(500, "down");
        let error = session.qh65b2::<Empty>("listTeams.action", None);
        assert!(matches!(error.await, Err(Error::Http { status: 500 })));

        server.fail_with_status(200, "not a plist");
        let error = session.qh65b2::<Empty>("listTeams.action", None);
        assert!(matches!(error.await, Err(Error::Parsing(_))));

        // A response that doesn't match the expected type.
        #[derive(Debug, serde::Deserialize)]
        #[allow(dead_code)]
        struct Teams {
            teams: Vec<String>,
        }
        server.fail_with_status(200, "<plist><dict/></plist>");
        let error = session.qh65b2::<Teams>("listTeams.action", None);
        assert!(matches!(error.await, Err(Error::Parsing(_))));
    }
}

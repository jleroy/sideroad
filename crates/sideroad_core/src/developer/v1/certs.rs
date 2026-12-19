use base64::{Engine, engine::general_purpose::STANDARD};
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

use super::{DeveloperSession, RequestType};
use crate::developer_endpoint;

use crate::Error;

impl DeveloperSession {
    /// Returns the development certificates of the team, as QH
    /// `listAllDevelopmentCerts.action` did: never distribution certificates,
    /// which could otherwise be revoked when resetting the certificate.
    pub async fn v1_list_certs(&self, team_id: &String) -> Result<Vec<Certificate>, Error> {
        let endpoint = developer_endpoint!("/v1/certificates");

        let body = json!({
            "teamId": team_id,
            "urlEncodedQueryParams": format!(
                "teamId={team_id}&filter[certificateType]=DEVELOPMENT,IOS_DEVELOPMENT&limit=200"
            )
        });

        let response = self
            .v1_send_request(&endpoint, Some(body), Some(RequestType::Get))
            .await?;
        let response_data: CertificatesResponse = serde_json::from_value(response)?;

        Ok(response_data.data)
    }

    /// Creates an Apple Development certificate from the CSR.
    pub async fn v1_submit_cert_csr(
        &self,
        team_id: &String,
        csr_data: String,
        machine_name: &String,
    ) -> Result<Certificate, Error> {
        let endpoint = developer_endpoint!("/v1/certificates");

        let body = json!({
            "data": {
                "type": "certificates",
                "attributes": {
                    "certificateType": "DEVELOPMENT",
                    "teamId": team_id,
                    "csrContent": csr_data,
                    "machineName": machine_name,
                    "machineId": Uuid::new_v4().to_string().to_uppercase()
                }
            }
        });

        let response = self
            .v1_send_request(&endpoint, Some(body), Some(RequestType::Post))
            .await?;
        let response_data: CertificateResponse = serde_json::from_value(response)?;

        Ok(response_data.data)
    }

    pub async fn v1_revoke_cert(&self, team_id: &String, id: &String) -> Result<(), Error> {
        let endpoint = developer_endpoint!(&format!("/v1/certificates/{id}"));

        let body = json!({ "teamId": team_id });

        self.v1_send_request(&endpoint, Some(body), Some(RequestType::Delete))
            .await?;

        Ok(())
    }
}

#[derive(Deserialize, Debug)]
pub struct CertificatesResponse {
    pub data: Vec<Certificate>,
}

#[derive(Deserialize, Debug)]
pub struct CertificateResponse {
    pub data: Certificate,
}

#[derive(Deserialize, Debug, Clone)]
pub struct Certificate {
    pub id: String,
    pub attributes: CertificateAttributes,
}

#[allow(dead_code)]
#[derive(Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct CertificateAttributes {
    pub name: String,
    pub certificate_type: String,
    pub serial_number: String,
    /// Base64-encoded DER.
    pub certificate_content: Option<String>,
    pub machine_id: Option<String>,
    pub machine_name: Option<String>,
    pub expiration_date: Option<String>,
}

impl Certificate {
    /// The DER content of the certificate.
    pub fn content(&self) -> Option<Vec<u8>> {
        STANDARD
            .decode(self.attributes.certificate_content.as_ref()?)
            .ok()
    }

    /// When the certificate expires, read from the certificate itself.
    pub fn expiration_date(&self) -> Option<std::time::SystemTime> {
        let certificate = x509_certificate::X509Certificate::from_der(self.content()?).ok()?;
        Some(certificate.validity_not_after().into())
    }
}

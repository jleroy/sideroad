//! Development certificates of the team.

use std::time::SystemTime;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use serde::Deserialize;
use serde_json::json;

use crate::transport::Resource;
use crate::{CertificateId, Error, Session, TeamId};

/// A development certificate of the team.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Certificate {
    pub id: CertificateId,
    pub name: String,
    pub serial_number: String,
    /// Name of the machine that requested it, such as "Jane's MacBook".
    pub machine_name: Option<String>,
    /// Identifier that the machine chose for itself, a UUID: SideStore
    /// finds its certificate by it.
    pub machine_id: Option<String>,
    /// The certificate, in DER.
    pub content: Option<Vec<u8>>,
}

impl Certificate {
    /// When the certificate expires, read from the certificate itself.
    pub fn expiration_date(&self) -> Option<SystemTime> {
        let content = self.content.as_deref()?;
        let certificate =
            x509_certificate::X509Certificate::from_der(content).ok()?;
        Some(certificate.validity_not_after().into())
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Attributes {
    name: String,
    serial_number: String,
    machine_name: Option<String>,
    machine_id: Option<String>,
    /// The certificate in DER, in Base64.
    certificate_content: Option<String>,
}

impl From<Resource<Attributes>> for Certificate {
    fn from(resource: Resource<Attributes>) -> Self {
        let attributes = resource.attributes;
        Self {
            id: CertificateId(resource.id),
            name: attributes.name,
            serial_number: attributes.serial_number,
            machine_name: attributes.machine_name,
            machine_id: attributes.machine_id,
            content: attributes
                .certificate_content
                .and_then(|content| BASE64.decode(content).ok()),
        }
    }
}

impl Session {
    /// Development certificates of the team.
    pub async fn certificates(
        &self,
        team: &TeamId,
    ) -> Result<Vec<Certificate>, Error> {
        let query = format!(
            "teamId={team}&filter[certificateType]=DEVELOPMENT,\
             IOS_DEVELOPMENT&limit=200"
        );
        let resources = self.list(team, "certificates", &query).await?;
        Ok(resources.into_iter().map(Certificate::from).collect())
    }

    /// Requests a development certificate for the key of `csr`, a
    /// certificate signing request in PEM. Fails with error 7460 when the
    /// team has too many.
    pub async fn create_certificate(
        &self,
        team: &TeamId,
        csr: &str,
        machine_name: &str,
    ) -> Result<Certificate, Error> {
        let machine_id = uuid::Uuid::new_v4().to_string().to_uppercase();
        let data = json!({
            "type": "certificates",
            "attributes": {
                "certificateType": "DEVELOPMENT",
                "teamId": team.0,
                "csrContent": csr,
                "machineName": machine_name,
                "machineId": machine_id,
            },
        });
        Ok(self.create("certificates", data).await?.into())
    }

    pub async fn revoke_certificate(
        &self,
        team: &TeamId,
        id: &CertificateId,
    ) -> Result<(), Error> {
        self.delete(team, &format!("certificates/{id}")).await
    }
}

#[cfg(test)]
mod tests {
    use crate::testing::FakeDeveloper;

    #[tokio::test]
    async fn creates_lists_and_revokes_certificates() {
        let server = FakeDeveloper::start().await;
        let session = server.session();
        let team = server.team();
        let certificate = session
            .create_certificate(&team, "CSR", "This Mac")
            .await
            .unwrap();
        assert_eq!(certificate.machine_name.as_deref(), Some("This Mac"));
        let machine_id = certificate.machine_id.as_deref().unwrap();
        assert!(uuid::Uuid::parse_str(machine_id).is_ok());
        let expiration = certificate.expiration_date().unwrap();
        assert!(expiration > std::time::SystemTime::now());

        let certificates = session.certificates(&team).await.unwrap();
        assert_eq!(certificates, [certificate.clone()]);

        session
            .revoke_certificate(&team, &certificate.id)
            .await
            .unwrap();
        assert!(session.certificates(&team).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn has_no_expiration_date_without_a_valid_content() {
        let server = FakeDeveloper::start().await;
        let team = server.team();
        server.insert("certificates", serde_json::json!({
            "name": "Broken", "serialNumber": "1", "certificateContent": "AAAA",
        }));
        server.insert(
            "certificates",
            serde_json::json!({
                "name": "Empty", "serialNumber": "2",
            }),
        );
        let certificates = server.session().certificates(&team).await;
        let certificates = certificates.unwrap();
        assert_eq!(certificates[0].content.as_deref(), Some(&[0u8; 3][..]));
        assert_eq!(certificates[0].expiration_date(), None);
        assert_eq!(certificates[1].expiration_date(), None);
    }
}

//! The signing identity of an account in a team: a development certificate
//! and its private key, which only this Mac has.

use std::str::FromStr;

use rsa::RsaPrivateKey;
use rsa::pkcs1::EncodeRsaPublicKey;
use rsa::pkcs8::{DecodePrivateKey, EncodePrivateKey, LineEnding};
use sideroad_developer::certificates::Certificate;
use sideroad_developer::{Session, TeamId};
use x509_cert::builder::{Builder, RequestBuilder};
use x509_cert::der::{Decode, EncodePem};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("The certificates of the team couldn't be read or created")]
    Developer(#[from] sideroad_developer::Error),
    /// Apple's error 7460: one must be revoked.
    #[error("The team has reached its limit of development certificates")]
    CertificateLimitReached,
    #[error("The saved private key is invalid")]
    InvalidKey,
    #[error("Apple didn't give the content of the certificate")]
    MissingContent,
    #[error("The certificate couldn't be created or read: {0}")]
    Certificate(String),
}

fn certificate_error(error: impl ToString) -> Error {
    Error::Certificate(error.to_string())
}

/// A certificate and its private key. Holds a secret: not `Debug`.
#[derive(Clone)]
pub struct SigningIdentity {
    /// The certificate, in DER.
    pub certificate: Vec<u8>,
    /// The private key, in PKCS#8 DER.
    pub key: Vec<u8>,
    pub serial_number: String,
    /// The identifier that the machine gave Apple, if any.
    pub machine_id: Option<String>,
}

/// Size of the keys created, which Apple requires.
const KEY_BITS: usize = 2048;

/// The identity of the account in `team`: the certificate whose private
/// key is `key` (PKCS#8 PEM), or else a new one, named after
/// `machine_name`. Returns the private key of a new certificate, to save.
pub async fn obtain(
    session: &Session,
    team: &TeamId,
    key: Option<&str>,
    machine_name: &str,
) -> Result<(SigningIdentity, Option<String>), Error> {
    if let Some(key) = key {
        let certificates = session.certificates(team).await?;
        // The certificate may have been revoked: a new one is made then.
        if let Some(certificate) = certificate_with_key(key, &certificates) {
            let key = RsaPrivateKey::from_pkcs8_pem(key)
                .map_err(|_| Error::InvalidKey)?;
            return identity(certificate.clone(), &key);
        }
    }
    let key = RsaPrivateKey::new(&mut rand_core::OsRng, KEY_BITS)
        .map_err(certificate_error)?;
    let request = signing_request(&key)?;
    let certificate = match session
        .create_certificate(team, &request, machine_name)
        .await
    {
        Err(sideroad_developer::Error::Apple { code: 7460, .. }) => {
            return Err(Error::CertificateLimitReached);
        }
        result => result?,
    };
    let pem = key
        .to_pkcs8_pem(LineEnding::LF)
        .map_err(certificate_error)?
        .to_string();
    let (identity, _) = identity(certificate, &key)?;
    Ok((identity, Some(pem)))
}

fn identity(
    certificate: Certificate,
    key: &RsaPrivateKey,
) -> Result<(SigningIdentity, Option<String>), Error> {
    let identity = SigningIdentity {
        certificate: certificate.content.ok_or(Error::MissingContent)?,
        key: key
            .to_pkcs8_der()
            .map_err(certificate_error)?
            .as_bytes()
            .to_vec(),
        serial_number: certificate.serial_number,
        machine_id: certificate.machine_id,
    };
    Ok((identity, None))
}

/// A certificate signing request for `key`, in PEM. Apple ignores its
/// subject.
fn signing_request(key: &RsaPrivateKey) -> Result<String, Error> {
    let signer = rsa::pkcs1v15::SigningKey::<sha2::Sha256>::new(key.clone());
    let subject = x509_cert::name::Name::from_str("CN=Sideroad")
        .map_err(certificate_error)?;
    RequestBuilder::new(subject, &signer)
        .map_err(certificate_error)?
        .build::<rsa::pkcs1v15::Signature>()
        .map_err(certificate_error)?
        .to_pem(LineEnding::LF)
        .map_err(certificate_error)
}

/// The certificate whose public key belongs to the private `key` (PKCS#8
/// PEM), found by its key alone: the machine name changes with the name of
/// the Mac.
pub fn certificate_with_key<'c>(
    key: &str,
    certificates: &'c [Certificate],
) -> Option<&'c Certificate> {
    let key = RsaPrivateKey::from_pkcs8_pem(key).ok()?;
    certificates.iter().find(|certificate| {
        certificate
            .content
            .as_deref()
            .is_some_and(|der| has_key(der, &key))
    })
}

/// Whether the certificate `der` is the one of the private `key`.
pub(crate) fn has_key(der: &[u8], key: &RsaPrivateKey) -> bool {
    let Ok(public) = key.to_public_key().to_pkcs1_der() else {
        return false;
    };
    x509_cert::Certificate::from_der(der).is_ok_and(|parsed| {
        let info = parsed.tbs_certificate.subject_public_key_info;
        info.subject_public_key.raw_bytes() == public.as_bytes()
    })
}

impl SigningIdentity {
    /// The certificate and its key as a PKCS#12 file.
    pub fn pkcs12(&self, password: &str) -> Result<Vec<u8>, Error> {
        let certificate =
            p12_keystore::Certificate::from_der(&self.certificate)
                .map_err(certificate_error)?;
        // Any identifier works, as long as it is the same for the key and
        // the certificate.
        let local_key_id = self.serial_number.as_bytes().to_vec();
        let chain = p12_keystore::PrivateKeyChain::new(
            self.key.clone(),
            local_key_id,
            vec![certificate],
        );
        let mut store = p12_keystore::KeyStore::new();
        store.add_entry(
            "sideroad",
            p12_keystore::KeyStoreEntry::PrivateKeyChain(chain),
        );
        store.writer(password).write().map_err(certificate_error)
    }
}

#[cfg(test)]
mod tests {
    use base64::Engine;
    use sideroad_developer::testing::FakeDeveloper;

    use super::*;
    use crate::testing::certificate_for;

    fn key() -> (RsaPrivateKey, String) {
        let key = RsaPrivateKey::new(&mut rand_core::OsRng, 1024).unwrap();
        let pem = key.to_pkcs8_pem(LineEnding::LF).unwrap().to_string();
        (key, pem)
    }

    #[tokio::test]
    async fn finds_the_certificate_of_the_key() {
        let server = FakeDeveloper::start().await;
        let (key, pem) = key();
        let content = base64::engine::general_purpose::STANDARD
            .encode(certificate_for(&key));
        server.insert(
            "certificates",
            serde_json::json!({
                "name": "Other", "serialNumber": "1",
            }),
        );
        server.insert(
            "certificates",
            serde_json::json!({
                "name": "Mine", "serialNumber": "2", "machineId": "M",
                "certificateContent": content,
            }),
        );
        let (identity, new_key) =
            obtain(&server.session(), &server.team(), Some(&pem), "Mac")
                .await
                .unwrap();
        assert!(new_key.is_none());
        assert_eq!(identity.serial_number, "2");
        assert_eq!(identity.machine_id.as_deref(), Some("M"));
        let pkcs12 = identity.pkcs12("secret").unwrap();
        let store =
            p12_keystore::KeyStore::from_pkcs12(&pkcs12, "secret").unwrap();
        assert_eq!(store.entries_count(), 1);
    }

    #[tokio::test]
    async fn creates_a_certificate_without_a_matching_one() {
        let server = FakeDeveloper::start().await;
        let (_, pem) = key();
        let (identity, new_key) =
            obtain(&server.session(), &server.team(), Some(&pem), "Mac")
                .await
                .unwrap();
        let new_key = new_key.unwrap();
        assert!(RsaPrivateKey::from_pkcs8_pem(&new_key).is_ok());
        assert_eq!(identity.serial_number, "1234");
        let request = server.last_created().unwrap();
        let csr = request["data"]["attributes"]["csrContent"]
            .as_str()
            .unwrap();
        assert!(csr.starts_with("-----BEGIN CERTIFICATE REQUEST-----"));
        assert_eq!(request["data"]["attributes"]["machineName"], "Mac");
    }

    #[tokio::test]
    async fn reports_the_certificate_limit_and_other_errors() {
        let server = FakeDeveloper::start().await;
        server.fail_with(serde_json::json!({ "errors": [{
            "resultCode": 7460, "detail": "limit",
        }]}));
        let result =
            obtain(&server.session(), &server.team(), None, "Mac").await;
        assert!(matches!(result, Err(Error::CertificateLimitReached)));
        server.fail_with(serde_json::json!({ "errors": [{
            "resultCode": 1100, "detail": "expired",
        }]}));
        let result =
            obtain(&server.session(), &server.team(), None, "Mac").await;
        assert!(matches!(result, Err(Error::Developer(_))));
    }

    #[test]
    fn requires_the_content_of_the_certificate() {
        let (key, _) = key();
        let certificate = Certificate {
            id: sideroad_developer::CertificateId("1".into()),
            name: String::new(),
            serial_number: String::new(),
            machine_name: None,
            machine_id: None,
            content: None,
        };
        assert!(matches!(
            identity(certificate, &key),
            Err(Error::MissingContent)
        ));
        assert!(certificate_with_key("not a key", &[]).is_none());
    }
}

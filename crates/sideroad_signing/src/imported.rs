//! Provisioning profiles imported with the private key of one of their
//! certificates, from a PKCS#12 file: they sign without an Apple Account.

use std::time::SystemTime;

use rsa::RsaPrivateKey;
use rsa::pkcs8::{DecodePrivateKey, EncodePrivateKey, LineEnding};
use x509_cert::der::Decode;

use crate::identity::has_key;
use crate::{Profile, SigningIdentity, profile};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Profile(#[from] profile::Error),
    #[error("The certificate needs a password")]
    PasswordRequired,
    #[error("The certificate password is incorrect")]
    IncorrectPassword,
    #[error("The certificate file is invalid")]
    InvalidFile(#[source] p12_keystore::error::Error),
    #[error("The certificate file has no private key")]
    MissingKey,
    #[error("The private key is invalid")]
    InvalidKey,
    #[error("The provisioning profile doesn't match this certificate")]
    Mismatch,
    #[error("The provisioning profile has expired")]
    ProfileExpired,
    #[error("The certificate has expired")]
    CertificateExpired,
}

/// A profile and the private key of its certificate, in PKCS#8 PEM. Holds a
/// secret: not `Debug`.
pub struct ImportedProfile {
    pub profile: Profile,
    pub key: String,
}

/// Imports `profile` with the private key of the `pkcs12` file, opened
/// without a password first. Refuses a profile that doesn't have the
/// certificate of the key, or that has expired at `now`.
pub fn import(
    profile: Vec<u8>,
    pkcs12: &[u8],
    password: &str,
    now: SystemTime,
) -> Result<ImportedProfile, Error> {
    let profile = Profile::parse(profile)?;
    let key = private_key(pkcs12, password)?;
    identity_with(&profile, &key, now)?;
    let key = key
        .to_pkcs8_pem(LineEnding::LF)
        .map_err(|_| Error::InvalidKey)?
        .to_string();
    Ok(ImportedProfile { profile, key })
}

/// The identity that signs with `profile`: its certificate whose private
/// key is `key` (PKCS#8 PEM). Fails if one of them has expired at `now`.
pub fn identity(
    profile: &Profile,
    key: &str,
    now: SystemTime,
) -> Result<SigningIdentity, Error> {
    let key =
        RsaPrivateKey::from_pkcs8_pem(key).map_err(|_| Error::InvalidKey)?;
    identity_with(profile, &key, now)
}

fn identity_with(
    profile: &Profile,
    key: &RsaPrivateKey,
    now: SystemTime,
) -> Result<SigningIdentity, Error> {
    let certificate = profile
        .certificates
        .iter()
        .find(|der| has_key(der, key))
        .ok_or(Error::Mismatch)?;
    if profile.has_expired(now) {
        return Err(Error::ProfileExpired);
    }
    // `has_key` parsed it already.
    let parsed = x509_cert::Certificate::from_der(certificate)
        .map_err(|_| Error::Mismatch)?;
    let tbs = parsed.tbs_certificate;
    if tbs.validity.not_after.to_system_time() <= now {
        return Err(Error::CertificateExpired);
    }
    let serial_number = tbs
        .serial_number
        .as_bytes()
        .iter()
        .map(|byte| format!("{byte:02X}"))
        .collect();
    Ok(SigningIdentity {
        certificate: certificate.clone(),
        key: key
            .to_pkcs8_der()
            .map_err(|_| Error::InvalidKey)?
            .as_bytes()
            .to_vec(),
        serial_number,
        machine_id: None,
    })
}

/// The private key of the `pkcs12` file: tried without a password, then
/// with `password`.
fn private_key(pkcs12: &[u8], password: &str) -> Result<RsaPrivateKey, Error> {
    let store = match p12_keystore::KeyStore::from_pkcs12(pkcs12, "") {
        Ok(store) => store,
        Err(error) if is_password_error(&error) => {
            if password.is_empty() {
                return Err(Error::PasswordRequired);
            }
            p12_keystore::KeyStore::from_pkcs12(pkcs12, password).map_err(
                |error| {
                    if is_password_error(&error) {
                        Error::IncorrectPassword
                    } else {
                        Error::InvalidFile(error)
                    }
                },
            )?
        }
        Err(error) => return Err(Error::InvalidFile(error)),
    };
    let (_, chain) = store.private_key_chain().ok_or(Error::MissingKey)?;
    RsaPrivateKey::from_pkcs8_der(chain.key()).map_err(|_| Error::InvalidKey)
}

/// Whether opening a PKCS#12 file failed because of its password: its MAC
/// doesn't match, or without a MAC, its content doesn't decrypt.
fn is_password_error(error: &p12_keystore::error::Error) -> bool {
    use p12_keystore::error::Error;
    matches!(error, Error::MacError(_) | Error::UnpadError)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::testing::{ProfileFixture, identity as test_identity};

    fn fixture(identity: &SigningIdentity) -> Vec<u8> {
        ProfileFixture {
            uuid: "UUID-1".into(),
            certificates: vec![vec![0], identity.certificate.clone()],
            ..ProfileFixture::new("TEAM000001", "*")
        }
        .build()
    }

    #[test]
    fn imports_a_profile_with_the_key_of_its_certificate() {
        let identity = test_identity();
        let now = SystemTime::now();
        for password in ["", "secret"] {
            let pkcs12 = identity.pkcs12(password).unwrap();
            let imported =
                import(fixture(&identity), &pkcs12, password, now).unwrap();
            assert_eq!(imported.profile.uuid, "UUID-1");
            assert!(imported.key.starts_with("-----BEGIN PRIVATE KEY-----"));
            let signing =
                super::identity(&imported.profile, &imported.key, now).unwrap();
            assert_eq!(signing.certificate, identity.certificate);
            assert_eq!(signing.key, identity.key);
            assert_eq!(signing.serial_number, "07");
        }
    }

    #[test]
    fn asks_for_the_right_password() {
        let identity = test_identity();
        let pkcs12 = identity.pkcs12("secret").unwrap();
        let now = SystemTime::now();
        let result = import(fixture(&identity), &pkcs12, "", now);
        assert!(matches!(result, Err(Error::PasswordRequired)));
        let result = import(fixture(&identity), &pkcs12, "wrong", now);
        assert!(matches!(result, Err(Error::IncorrectPassword)));
        let result = import(fixture(&identity), b"bad", "", now);
        assert!(matches!(result, Err(Error::InvalidFile(_))));
        let mut corrupted = pkcs12.clone();
        corrupted[0] = 0;
        let result = import(fixture(&identity), &corrupted, "x", now);
        assert!(matches!(result, Err(Error::InvalidFile(_))));
        let result = import(b"bad".to_vec(), &pkcs12, "secret", now);
        assert!(matches!(result, Err(Error::Profile(_))));
    }

    #[test]
    fn reports_an_incorrect_password_and_a_missing_key() {
        let identity = test_identity();
        let pkcs12 = identity.pkcs12("secret").unwrap();
        assert!(matches!(
            private_key(&pkcs12, "other"),
            Err(Error::IncorrectPassword)
        ));
        let store = p12_keystore::KeyStore::new();
        let empty = store.writer("").write().unwrap();
        assert!(matches!(private_key(&empty, ""), Err(Error::MissingKey)));
    }

    #[test]
    fn refuses_another_certificate_and_expired_ones() {
        let identity = test_identity();
        let other = test_identity();
        let now = SystemTime::now();
        let pkcs12 = other.pkcs12("").unwrap();
        let result = import(fixture(&identity), &pkcs12, "", now);
        assert!(matches!(result, Err(Error::Mismatch)));

        let pkcs12 = identity.pkcs12("").unwrap();
        let expired = ProfileFixture {
            expiration: Some(now),
            certificates: vec![identity.certificate.clone()],
            ..ProfileFixture::new("TEAM000001", "*")
        };
        let result = import(expired.build(), &pkcs12, "", now);
        assert!(matches!(result, Err(Error::ProfileExpired)));

        // The test certificate is valid for an hour.
        let later = now + Duration::from_secs(7200);
        let result = import(fixture(&identity), &pkcs12, "", later);
        assert!(matches!(result, Err(Error::CertificateExpired)));

        let profile = Profile::parse(fixture(&identity)).unwrap();
        let result = super::identity(&profile, "not a key", now);
        assert!(matches!(result, Err(Error::InvalidKey)));
    }
}

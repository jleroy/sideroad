//! Sign-in with SRP-6a (RFC 5054, 2048-bit group, SHA-256), as AuthKit
//! does.

use aes::Aes256;
use cbc::cipher::block_padding::Pkcs7;
use cbc::cipher::{BlockModeDecrypt, KeyIvInit};
use plist::{Dictionary, Value};
use sha2::{Digest, Sha256};
use srp::groups::G2048;

use super::{
    Challenge, Error, GrandSlam, Session, SignIn, SignedIn, data, hmac,
    parsing, string,
};
use crate::Adsid;

impl GrandSlam {
    /// Signs in with the email address (or phone number) and the password
    /// of an Apple Account.
    pub async fn sign_in(
        &self,
        username: &str,
        password: &str,
    ) -> Result<SignIn, Error> {
        let username = username.to_lowercase();
        // Apple leaves the username out of `x`.
        let client = srp::Client::<G2048, Sha256>::new_with_options(false);
        let a: [u8; 32] = rand::random();
        let headers = self.anisette.headers().await?;

        let init = Dictionary::from_iter([
            (
                "A2k".to_owned(),
                Value::Data(client.compute_public_ephemeral(&a)),
            ),
            ("cpd".to_owned(), self.cpd(&headers)),
            ("o".to_owned(), Value::String("init".to_owned())),
            (
                "ps".to_owned(),
                Value::Array(vec!["s2k".into(), "s2k_fo".into()]),
            ),
            ("u".to_owned(), Value::String(username.clone())),
        ]);
        let response = self.post_service(init, &headers).await?;
        let salt = data(&response, "s")?;
        let b_pub = data(&response, "B")?;
        let iterations = response
            .get("i")
            .and_then(Value::as_unsigned_integer)
            .and_then(|i| u32::try_from(i).ok())
            .ok_or_else(|| Error::Parsing("no i".to_owned()))?;
        let cookie = string(&response, "c")?;
        let protocol = string(&response, "sp").unwrap_or("s2k");
        let key = password_key(password, salt, iterations, protocol);
        let verifier = client
            .process_reply(&a, username.as_bytes(), &key, salt, b_pub)
            .map_err(|_| Error::ServerProof)?;

        let complete = Dictionary::from_iter([
            ("M1".to_owned(), Value::Data(verifier.proof().to_vec())),
            ("c".to_owned(), Value::String(cookie.to_owned())),
            ("cpd".to_owned(), self.cpd(&headers)),
            ("o".to_owned(), Value::String("complete".to_owned())),
            ("u".to_owned(), Value::String(username.clone())),
        ]);
        let response = self.post_service(complete, &headers).await?;
        verifier
            .verify_server(data(&response, "M2")?)
            .map_err(|_| Error::ServerProof)?;
        // The premaster secret, not its hash, keys the `spd`: this is what
        // works with Apple.
        let spd = decrypt_spd(verifier.key(), data(&response, "spd")?)?;
        let spd: Dictionary = plist::from_bytes(&spd).map_err(parsing)?;
        let session = Session::from_spd(&spd)?;
        let status = response.get("Status").and_then(Value::as_dictionary);
        let field = |key| status.and_then(|status| status.get(key));

        let two_factor = |push| {
            Challenge::by_device(
                self,
                &username,
                password,
                session.clone(),
                push,
            )
        };
        match field("au").and_then(Value::as_string) {
            Some("trustedDeviceSecondaryAuth") => {
                Ok(SignIn::NeedsCode(two_factor(true).await?))
            }
            Some("secondaryAuth") => Ok(SignIn::NeedsCode(
                Challenge::by_sms(self, &username, password, session).await?,
            )),
            // A password-equivalent token means the account is signed in
            // despite the extra step.
            Some(step) if !has_password_token(&spd) => {
                Err(Error::UnsupportedStep(step.to_owned()))
            }
            None if field("hsc").and_then(Value::as_signed_integer)
                == Some(409) =>
            {
                // The code was already sent to the devices.
                Ok(SignIn::NeedsCode(two_factor(false).await?))
            }
            _ => Ok(SignIn::Done(self.signed_in(&spd, session))),
        }
    }

    fn signed_in(&self, spd: &Dictionary, session: Session) -> SignedIn {
        let text = |key| string(spd, key).unwrap_or_default().to_owned();
        SignedIn {
            adsid: Adsid(session.adsid.clone()),
            name: string(spd, "acname").ok().map(str::to_owned),
            first_name: text("fn"),
            last_name: text("ln"),
            session,
            grandslam: self.clone(),
        }
    }
}

/// Key derived from the password: PBKDF2 of its SHA-256, in hexadecimal
/// for `s2k_fo`.
pub(crate) fn password_key(
    password: &str,
    salt: &[u8],
    iterations: u32,
    protocol: &str,
) -> [u8; 32] {
    let digest = Sha256::digest(password.as_bytes());
    let input = if protocol == "s2k_fo" {
        hex::encode(digest).into_bytes()
    } else {
        digest.to_vec()
    };
    let mut key = [0; 32];
    pbkdf2::pbkdf2_hmac::<Sha256>(&input, salt, iterations, &mut key);
    key
}

/// Decrypts the `spd` (AES-256-CBC with keys derived from the SRP secret).
fn decrypt_spd(secret: &[u8], spd: &[u8]) -> Result<Vec<u8>, Error> {
    let key = hmac(secret, &[b"extra data key:"]);
    let iv = hmac(secret, &[b"extra data iv:"]);
    let iv = iv.get(..16).unwrap_or_default();
    cbc::Decryptor::<Aes256>::new_from_slices(&key, iv)
        .map_err(parsing)?
        .decrypt_padded_vec::<Pkcs7>(spd)
        .map_err(|_| Error::Parsing("the spd can't be decrypted".to_owned()))
}

/// Whether the `spd` holds a password-equivalent token (PET).
fn has_password_token(spd: &Dictionary) -> bool {
    spd.get("t")
        .and_then(Value::as_dictionary)
        .and_then(|tokens| tokens.get("com.apple.gs.idms.pet"))
        .and_then(Value::as_dictionary)
        .and_then(|pet| pet.get("token"))
        .and_then(Value::as_string)
        .is_some()
}

#[cfg(test)]
pub(crate) mod tests {
    use aes::Aes256;
    use cbc::cipher::{BlockModeEncrypt, KeyIvInit};

    use super::*;

    /// Encrypts an `spd` as Apple does, for the fake server.
    pub(crate) fn encrypt_spd(secret: &[u8], spd: &[u8]) -> Vec<u8> {
        let key = hmac(secret, &[b"extra data key:"]);
        let iv = hmac(secret, &[b"extra data iv:"]);
        cbc::Encryptor::<Aes256>::new_from_slices(&key, &iv[..16])
            .unwrap()
            .encrypt_padded_vec::<Pkcs7>(spd)
    }

    #[test]
    fn derives_the_password_key_for_both_protocols() {
        let s2k = password_key("pass", b"salt", 10, "s2k");
        let s2k_fo = password_key("pass", b"salt", 10, "s2k_fo");
        assert_ne!(s2k, s2k_fo);
        let mut expected = [0; 32];
        let digest = Sha256::digest(b"pass");
        pbkdf2::pbkdf2_hmac::<Sha256>(&digest, b"salt", 10, &mut expected);
        assert_eq!(s2k, expected);
    }

    #[test]
    fn decrypts_the_spd() {
        let spd = encrypt_spd(b"secret", b"<plist/>");
        assert_eq!(decrypt_spd(b"secret", &spd).unwrap(), b"<plist/>");
        let error = decrypt_spd(b"other", &spd).err().unwrap();
        assert!(matches!(error, Error::Parsing(_)));
    }

    #[test]
    fn finds_the_password_token() {
        let pet = Dictionary::from_iter([(
            "token".to_owned(),
            Value::String("PET".to_owned()),
        )]);
        let tokens = Dictionary::from_iter([(
            "com.apple.gs.idms.pet".to_owned(),
            Value::Dictionary(pet),
        )]);
        let spd = Dictionary::from_iter([(
            "t".to_owned(),
            Value::Dictionary(tokens),
        )]);
        assert!(has_password_token(&spd));
        assert!(!has_password_token(&Dictionary::new()));
    }
}

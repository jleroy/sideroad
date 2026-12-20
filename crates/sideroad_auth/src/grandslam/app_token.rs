//! Token of the developer services, asked once signed in.

use aes::Aes256;
use aes_gcm::aead::consts::U16;
use aes_gcm::{AeadInOut, AesGcm, KeyInit, Nonce};
use plist::{Dictionary, Value};

use super::{Error, SignedIn, data, hmac, parsing};
use crate::GsToken;

/// Service of Xcode, which covers the developer services.
const XCODE_SERVICE: &str = "com.apple.gs.xcode.auth";

/// Prefix of the encrypted tokens, also their additional data.
const TOKEN_HEADER: &[u8] = b"XYZ";

impl SignedIn {
    /// Asks GrandSlam for the token of the developer services.
    pub async fn gs_token(&self) -> Result<GsToken, Error> {
        let session = &self.session;
        let grandslam = &self.grandslam;
        let headers = grandslam.anisette.headers().await?;
        let checksum = hmac(
            &session.session_key,
            &[
                b"apptokens",
                session.adsid.as_bytes(),
                XCODE_SERVICE.as_bytes(),
            ],
        );
        let request = Dictionary::from_iter([
            ("app".to_owned(), Value::Array(vec![XCODE_SERVICE.into()])),
            ("c".to_owned(), Value::Data(session.cookie.clone())),
            ("checksum".to_owned(), Value::Data(checksum)),
            ("cpd".to_owned(), grandslam.cpd(&headers)),
            ("o".to_owned(), Value::String("apptokens".to_owned())),
            ("t".to_owned(), Value::String(session.idms_token.clone())),
            ("u".to_owned(), Value::String(session.adsid.clone())),
        ]);
        let response = grandslam.post_service(request, &headers).await?;
        let tokens =
            decrypt_tokens(&session.session_key, data(&response, "et")?)?;
        tokens
            .get("t")
            .and_then(Value::as_dictionary)
            .and_then(|tokens| tokens.get(XCODE_SERVICE))
            .and_then(Value::as_dictionary)
            .and_then(|token| token.get("token"))
            .and_then(Value::as_string)
            .map(|token| GsToken(token.to_owned()))
            .ok_or_else(|| Error::Parsing("no token".to_owned()))
    }
}

/// Decrypts the tokens: "XYZ", a 16-byte IV, then AES-256-GCM with the
/// session key.
fn decrypt_tokens(key: &[u8], encrypted: &[u8]) -> Result<Dictionary, Error> {
    let invalid = || Error::Parsing("the tokens can't be decrypted".to_owned());
    let (header, rest) = encrypted.split_at_checked(3).ok_or_else(invalid)?;
    let (iv, ciphertext) = rest.split_at_checked(16).ok_or_else(invalid)?;
    if header != TOKEN_HEADER {
        return Err(invalid());
    }
    let cipher = AesGcm::<Aes256, U16>::new_from_slice(key).map_err(parsing)?;
    let nonce = Nonce::<U16>::try_from(iv).map_err(parsing)?;
    let mut buffer = ciphertext.to_vec();
    cipher
        .decrypt_in_place(&nonce, TOKEN_HEADER, &mut buffer)
        .map_err(|_| invalid())?;
    plist::from_bytes(&buffer).map_err(parsing)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Encrypts tokens as Apple does, for the fake server.
    pub(crate) fn encrypt_tokens(key: &[u8], tokens: &[u8]) -> Vec<u8> {
        let cipher = AesGcm::<Aes256, U16>::new_from_slice(key).unwrap();
        let iv = [9; 16];
        let mut buffer = tokens.to_vec();
        cipher
            .encrypt_in_place(
                &Nonce::<U16>::from(iv),
                TOKEN_HEADER,
                &mut buffer,
            )
            .unwrap();
        [TOKEN_HEADER, &iv, &buffer].concat()
    }

    pub(crate) const SERVICE: &str = XCODE_SERVICE;

    #[test]
    fn decrypts_the_tokens() {
        let key = [3; 32];
        let encrypted = encrypt_tokens(&key, b"<plist><dict/></plist>");
        assert!(decrypt_tokens(&key, &encrypted).unwrap().is_empty());
    }

    #[test]
    fn refuses_invalid_tokens() {
        let key = [3; 32];
        let mut encrypted = encrypt_tokens(&key, b"<plist><dict/></plist>");
        assert!(decrypt_tokens(&[4; 32], &encrypted).is_err());
        assert!(decrypt_tokens(&key[..5], &encrypted).is_err());
        assert!(decrypt_tokens(&key, b"XY").is_err());
        assert!(decrypt_tokens(&key, b"XYZ0123").is_err());
        encrypted[0] = b'A';
        assert!(decrypt_tokens(&key, &encrypted).is_err());
        let not_plist = encrypt_tokens(&key, b"nope");
        assert!(decrypt_tokens(&key, &not_plist).is_err());
    }
}

use sha2::{Digest, Sha256};
use uuid::Uuid;

/// Identity of this machine for Apple, created by provisioning. Apple binds
/// the sessions to it: losing it expires every session.
#[derive(Clone)]
pub struct Identity {
    /// Random identifier of the machine.
    pub device_id: [u8; 16],
    /// What ADI keeps after provisioning (`adi.pb`).
    pub provisioning_data: Vec<u8>,
}

/// Keeps the identity of the machine, which only the app stores. Called
/// from background tasks.
pub trait IdentityStore: Send + Sync {
    fn identity(&self) -> Option<Identity>;
    /// Called after each provisioning.
    fn save_identity(&self, identity: &Identity);
}

/// `X-Mme-Device-Id`: the identifier as a lowercase UUID.
pub(crate) fn device_uuid(device_id: &[u8; 16]) -> String {
    Uuid::from_bytes(*device_id).to_string()
}

/// `X-Apple-I-MD-LU`: the SHA-256 of the identifier, in hexadecimal.
pub(crate) fn local_user_id(device_id: &[u8; 16]) -> String {
    hex::encode(Sha256::digest(device_id))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn derives_the_headers_from_the_identifier() {
        let id = [0xab; 16];
        assert_eq!(device_uuid(&id), "abababab-abab-abab-abab-abababababab");
        assert_eq!(local_user_id(&id).len(), 64);
        assert_eq!(local_user_id(&id), local_user_id(&id).to_lowercase());
    }
}

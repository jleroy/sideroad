use std::{fs, path::PathBuf, vec};

use apple_codesign::{
    SigningSettings,
    cryptography::{InMemoryPrivateKey, PrivateKey},
};
// TODO: why do we have pem and pem_rfc7468 deps again?
use pem_rfc7468::{LineEnding, encode_string};
use rand::rngs::OsRng;
use rcgen::{DnType, KeyPair, PKCS_RSA_SHA256};
use rsa::{
    RsaPrivateKey,
    pkcs1::EncodeRsaPublicKey,
    pkcs8::{DecodePrivateKey, EncodePrivateKey},
};
use x509_certificate::{CapturedX509Certificate, X509Certificate};

use crate::{
    Error,
    developer::{DeveloperSession, v1::certs::Certificate},
};

pub(crate) const MACHINE_NAME: &str = "Sideroad";

pub struct CertificateIdentity {
    pub cert: Option<CapturedX509Certificate>,
    pub key: Option<Box<dyn PrivateKey>>,
    pub machine_id: Option<String>,
    pub serial_number: Option<String>,
    pub p12_data: Option<Vec<u8>>,
    pub new: bool,
}

impl CertificateIdentity {
    // Use for cli context or if you actually store pems? why would you do that though
    pub async fn new_with_paths(
        paths: Option<Vec<PathBuf>>,
    ) -> Result<Self, Error> {
        let mut cert = Self {
            cert: None,
            key: None,
            machine_id: None,
            p12_data: None,
            serial_number: None,
            new: false,
        };

        if let Some(paths) = paths {
            for path in &paths {
                let pem_data = fs::read(path)?;
                cert.resolve_certificate_from_contents(pem_data)?;
            }
        }

        Ok(cert)
    }

    /// Gets the certificate of the team on disk, under
    /// `<config_path>/keys/<team_id>/key.pem`, creating it if needed.
    pub async fn new_with_session(
        session: &DeveloperSession,
        config_path: PathBuf,
        machine_name: Option<String>,
        team_id: &String,
        is_export: bool,
    ) -> Result<Self, Error> {
        let key_path = Self::key_dir(config_path, team_id)?.join("key.pem");
        let key = if key_path.exists() {
            Some(fs::read_to_string(&key_path)?)
        } else {
            None
        };
        let (identity, new_key) = Self::new_with_key(
            session,
            key.as_deref(),
            machine_name,
            team_id,
            is_export,
        )
        .await?;
        if let Some(new_key) = new_key {
            fs::write(&key_path, new_key)?;
        }
        Ok(identity)
    }

    /// Gets the certificate of the team whose private key is `key`, or
    /// creates a new one when there's no key or no certificate matches it.
    /// Returns the identity, and the private key of the new certificate if
    /// one was created.
    pub async fn new_with_key(
        session: &DeveloperSession,
        key: Option<&str>,
        machine_name: Option<String>,
        team_id: &String,
        is_export: bool,
    ) -> Result<(Self, Option<String>), Error> {
        let machine_name =
            machine_name.unwrap_or_else(|| MACHINE_NAME.to_string());

        let mut identity = Self {
            cert: None,
            key: None,
            machine_id: None,
            p12_data: None,
            serial_number: None,
            new: false,
        };

        let certs = session.v1_list_certs(team_id).await?;

        // The key may no longer match a certificate: it was revoked.
        let existing = match key {
            Some(key) => {
                let priv_key = RsaPrivateKey::from_pkcs8_pem(key)?;
                identity
                    .find_certificate(certs, &priv_key)
                    .await?
                    .map(|certificate| (certificate, priv_key))
            }
            None => None,
        };
        let (certificate, priv_key) = match existing {
            Some(existing) => existing,
            None => {
                identity.new = true;
                identity
                    .request_new_certificate(session, team_id, &machine_name)
                    .await?
            }
        };

        let cert_pem = encode_string(
            "CERTIFICATE",
            LineEnding::LF,
            &certificate.content().ok_or(Error::CertificatePemMissing)?,
        )
        .map_err(|e| Error::Certificate(e.to_string()))?;
        let key_pem = priv_key.to_pkcs8_pem(Default::default())?.to_string();
        let new_key = identity.new.then(|| key_pem.clone());
        let key_pair = [cert_pem.into_bytes(), key_pem.into_bytes()];

        if let Some(p12_data) = identity.create_pkcs12(&key_pair, is_export) {
            identity.p12_data = Some(p12_data);
        }

        for pem in key_pair {
            identity.resolve_certificate_from_contents(pem)?;
        }

        Ok((identity, new_key))
    }

    // <config_path>/keys/<team_id>
    fn key_dir(path: PathBuf, team_id: &String) -> Result<PathBuf, Error> {
        let dir = path.join("keys").join(team_id);

        fs::create_dir_all(&dir)?;

        Ok(dir)
    }

    fn set_machine_id(&mut self, machine_id: String) {
        self.machine_id = Some(machine_id);
    }

    fn set_serial_number(&mut self, serial_number: String) {
        self.serial_number = Some(serial_number);
    }

    // TODO: cleanest p12 code of them all
    // the main horror about p12 creation is that we rely on p12-keystore which is
    // just another unnecessary dependency, but the p12 crate that applecodesign-rs
    // uses has no support for modern encryption, hopefully this doesn't add that
    // much more bloat
    pub fn create_pkcs12(
        &self,
        data: &[Vec<u8>; 2],
        is_export: bool,
    ) -> Option<Vec<u8>> {
        let cert_der = pem::parse(&data[0]).ok()?.contents().to_vec();
        let key_der = pem::parse(&data[1]).ok()?.contents().to_vec();

        let cert = p12_keystore::Certificate::from_der(&cert_der).ok()?;

        let local_key_id = {
            use sha1::{Digest, Sha1};
            let mut hasher = Sha1::new();
            hasher.update(&key_der);
            let hash = hasher.finalize();
            hash[..8].to_vec()
        };

        let key_chain = p12_keystore::PrivateKeyChain::new(
            key_der,
            local_key_id,
            vec![cert],
        );

        let mut keystore = p12_keystore::KeyStore::new();
        keystore.add_entry(
            "sideroad",
            p12_keystore::KeyStoreEntry::PrivateKeyChain(key_chain),
        );

        // when exporting the user has no idea what the password is, just dont set one
        // otherwise, when not exporting (used for SideStore/AltStore) we use the
        // machine_id since it needs it to locate a matching certificate
        let password = if is_export {
            "".to_string()
        } else {
            self.machine_id.as_deref().unwrap_or("").to_string()
        };

        let writer = keystore.writer(&password);
        writer.write().ok()
    }

    // applecodesign-rs needs our contents as strings to sign
    fn resolve_certificate_from_contents(
        &mut self,
        contents: Vec<u8>,
    ) -> Result<(), Error> {
        for pem in pem::parse_many(contents).map_err(Error::Pem)? {
            match pem.tag() {
                "CERTIFICATE" => {
                    self.cert = Some(CapturedX509Certificate::from_der(
                        pem.contents(),
                    )?);
                }
                "PRIVATE KEY" => {
                    self.key = Some(Box::new(
                        InMemoryPrivateKey::from_pkcs8_der(pem.contents())?,
                    ));
                }
                "RSA PRIVATE KEY" => {
                    self.key = Some(Box::new(
                        InMemoryPrivateKey::from_pkcs1_der(pem.contents())?,
                    ));
                }
                tag => log::debug!("(unhandled PEM tag {}; ignoring)", tag),
            }
        }

        Ok(())
    }
}

impl CertificateIdentity {
    async fn find_certificate(
        &mut self,
        certs: Vec<Certificate>,
        priv_key: &RsaPrivateKey,
    ) -> Result<Option<Certificate>, Error> {
        // Found by its public key only: the machine name changes with the
        // name of the Mac, and older certificates were named "AltStore".
        let Some(cert) = Self::certificate_with_key(certs, priv_key)? else {
            return Ok(None);
        };

        // We need to save the machine_id for our P12
        if let Some(ref machine_id) = cert.attributes.machine_id {
            self.set_machine_id(machine_id.clone());
        }

        self.set_serial_number(cert.attributes.serial_number.clone());

        Ok(Some(cert))
    }

    /// The certificate whose public key matches the private key.
    fn certificate_with_key(
        certs: Vec<Certificate>,
        priv_key: &RsaPrivateKey,
    ) -> Result<Option<Certificate>, Error> {
        let pub_key_der_obj =
            priv_key.to_public_key().to_pkcs1_der()?.as_bytes().to_vec();

        for cert in certs {
            if let Some(cert_content) = &cert.content() {
                let parsed_cert = X509Certificate::from_der(&cert_content)?;
                if pub_key_der_obj == parsed_cert.public_key_data().as_ref() {
                    return Ok(Some(cert));
                }
            }
        }

        Ok(None)
    }

    /// Identifier of the certificate whose private key is `key`, if it is
    /// among `certs`.
    pub fn certificate_id_with_key(
        key: &str,
        certs: &[Certificate],
    ) -> Option<String> {
        let priv_key = RsaPrivateKey::from_pkcs8_pem(key).ok()?;
        Self::certificate_with_key(certs.to_vec(), &priv_key)
            .ok()
            .flatten()
            .map(|cert| cert.id)
    }

    async fn request_new_certificate(
        &mut self,
        session: &DeveloperSession,
        team_id: &String,
        machine_name: &String,
    ) -> Result<(Certificate, RsaPrivateKey), Error> {
        let priv_key = RsaPrivateKey::new(&mut OsRng, 2048)?;
        let priv_key_der = priv_key.to_pkcs8_der()?;
        let priv_key_pair = KeyPair::from_der(priv_key_der.as_bytes())?;

        let mut params = rcgen::CertificateParams::new(vec![]);
        params.alg = &PKCS_RSA_SHA256;
        params.key_pair = Some(priv_key_pair);

        let dn = &mut params.distinguished_name;
        dn.push(DnType::CountryName, "US");
        dn.push(DnType::StateOrProvinceName, "STATE");
        dn.push(DnType::LocalityName, "LOCAL");
        dn.push(DnType::OrganizationName, "ORGNIZATION");
        dn.push(DnType::CommonName, "CN");

        let cert_csr =
            rcgen::Certificate::from_params(params)?.serialize_request_pem()?;

        // Apple limits the number of development certificates. Revoking one
        // could break the apps signed with it, or the tools using it (Xcode,
        // other team members…): the user chooses which one in the settings.
        let certificate = match session
            .v1_submit_cert_csr(&team_id, cert_csr, machine_name)
            .await
        {
            Ok(certificate) => certificate,
            // 7460 is for too many certificates (I think)
            Err(Error::DeveloperApi { result_code, .. })
                if result_code == 7460 =>
            {
                return Err(Error::CertificateLimitReached);
            }
            Err(e) => return Err(e),
        };

        // We need to save the machine_id for our P12
        if let Some(ref machine_id) = certificate.attributes.machine_id {
            self.set_machine_id(machine_id.clone());
        }

        self.set_serial_number(certificate.attributes.serial_number.clone());

        Ok((certificate, priv_key))
    }
}

impl CertificateIdentity {
    pub fn load_into_signing_settings<'settings, 'slf: 'settings>(
        &'slf self,
        settings: &'settings mut SigningSettings<'slf>,
    ) -> Result<(), Error> {
        let signing_cert =
            self.cert.clone().ok_or(Error::CertificatePemMissing)?;
        let signing_key =
            self.key.as_ref().ok_or(Error::CertificatePemMissing)?;

        settings
            .set_signing_key(signing_key.as_key_info_signer(), signing_cert);
        settings.chain_apple_certificates();
        settings.set_team_id_from_signing_certificate();

        Ok(())
    }
}

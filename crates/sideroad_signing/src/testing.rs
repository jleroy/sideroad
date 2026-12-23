//! Fixtures for the tests: bundles on disk and a minimal executable.

use std::fs;
use std::path::Path;

use apple_codesign_quick::{
    Container, MachOSigner, Requirements, SigningIdentity,
};
use macho::{HeaderBuilder, SectionInfo, SegmentInfo};
use plist::{Dictionary, Value};

use crate::Bundle;

const TEXT_SIZE: u64 = 0x4000;

/// An arm64 iOS executable that does nothing, with room for a signature.
pub fn executable() -> Vec<u8> {
    let section = SectionInfo {
        name: "__text".into(),
        segment_name: "__TEXT".into(),
        address: 0x1_0000_1000,
        size: 4,
        offset: 0x1000,
        alignment: 2,
        relocations_offset: 0,
        relocation_count: 0,
        flags: 0x8000_0400,
        reserved1: 0,
        reserved2: 0,
        reserved3: 0,
    };
    let text = SegmentInfo {
        name: "__TEXT".into(),
        vm_address: 0x1_0000_0000,
        vm_size: TEXT_SIZE,
        file_offset: 0,
        file_size: TEXT_SIZE,
        max_protection: 5,
        init_protection: 5,
        flags: 0,
        sections: vec![section],
    };
    let linkedit = SegmentInfo {
        name: "__LINKEDIT".into(),
        vm_address: 0x1_0000_0000 + TEXT_SIZE,
        vm_size: 0x4000,
        file_offset: TEXT_SIZE,
        file_size: 0,
        max_protection: 1,
        init_protection: 1,
        flags: 0,
        sections: Vec::new(),
    };
    let build_version = macho::BuildVersion {
        platform: 2,
        minimum_os: 15 << 16,
        sdk: 17 << 16,
        tools: Vec::new(),
    };
    let mut builder =
        HeaderBuilder::new(macho::CPU_TYPE_ARM64, 0, macho::MH_EXECUTE);
    builder.add_command(text.to_bytes().unwrap());
    builder.add_command(linkedit.to_bytes().unwrap());
    builder.add_command(build_version.to_bytes());
    let mut data = builder.build().unwrap();
    data.resize(TEXT_SIZE as usize, 0);
    data
}

/// `executable()` signed ad hoc with these entitlements.
pub fn executable_with(entitlements: Dictionary) -> Vec<u8> {
    let mut file = macho::MachO::parse(&executable()).unwrap();
    MachOSigner {
        identity: SigningIdentity::AdHoc,
        identifier: "com.example.app".into(),
        entitlements,
        requirements: Requirements::default(),
        container: Container::Standalone,
    }
    .sign(&mut file)
    .unwrap();
    file.into_bytes().unwrap()
}

/// A bundle `name` in `parent`, whose Info.plist has these strings.
pub fn write_bundle(
    parent: &Path,
    name: &str,
    info: &[(&str, &str)],
) -> Bundle {
    let path = parent.join(name);
    fs::create_dir_all(&path).unwrap();
    let info: Dictionary = info
        .iter()
        .map(|(key, value)| ((*key).to_owned(), Value::from(*value)))
        .collect();
    Value::Dictionary(info)
        .to_file_xml(path.join("Info.plist"))
        .unwrap();
    Bundle::open(path).unwrap()
}

/// `Example.app` in `parent`, `com.example.app`, with an executable.
pub fn app(parent: &Path) -> Bundle {
    let bundle = write_bundle(
        parent,
        "Example.app",
        &[
            ("CFBundleIdentifier", "com.example.app"),
            ("CFBundleName", "Example"),
            ("CFBundleExecutable", "Example"),
        ],
    );
    fs::write(bundle.path.join("Example"), executable()).unwrap();
    bundle
}

/// A provisioning profile of `team` for `identifier`, not really signed.
pub fn profile(team: &str, identifier: &str) -> Vec<u8> {
    ProfileFixture::new(team, identifier).build()
}

/// The content of a provisioning profile, for `build()`.
pub struct ProfileFixture {
    pub team: String,
    pub uuid: String,
    pub name: String,
    pub team_name: String,
    pub expiration: Option<std::time::SystemTime>,
    pub devices: Vec<String>,
    pub all_devices: bool,
    pub certificates: Vec<Vec<u8>>,
    pub entitlements: Dictionary,
}

impl ProfileFixture {
    /// A profile of `team` for `identifier`, with only the entitlements
    /// that every profile has.
    pub fn new(team: &str, identifier: &str) -> Self {
        Self {
            team: team.to_owned(),
            uuid: String::new(),
            name: String::new(),
            team_name: String::new(),
            expiration: None,
            devices: Vec::new(),
            all_devices: false,
            certificates: Vec::new(),
            entitlements: Dictionary::from_iter([
                (
                    "application-identifier".to_owned(),
                    Value::from(format!("{team}.{identifier}")),
                ),
                (
                    "com.apple.developer.team-identifier".to_owned(),
                    team.into(),
                ),
                ("get-task-allow".to_owned(), true.into()),
            ]),
        }
    }

    /// The profile file, not really signed.
    pub fn build(self) -> Vec<u8> {
        use cms::content_info::ContentInfo;
        use cms::signed_data::{EncapsulatedContentInfo, SignedData};
        use der::{Encode, asn1::OctetString};

        let mut plist = Dictionary::from_iter([
            (
                "TeamIdentifier".to_owned(),
                Value::Array(vec![self.team.into()]),
            ),
            (
                "Entitlements".to_owned(),
                Value::Dictionary(self.entitlements),
            ),
        ]);
        for (key, value) in [
            ("UUID", self.uuid),
            ("Name", self.name),
            ("TeamName", self.team_name),
        ] {
            if !value.is_empty() {
                plist.insert(key.to_owned(), value.into());
            }
        }
        if let Some(expiration) = self.expiration {
            plist.insert(
                "ExpirationDate".to_owned(),
                Value::Date(expiration.into()),
            );
        }
        if !self.devices.is_empty() {
            let devices = self.devices.into_iter().map(Value::from).collect();
            plist
                .insert("ProvisionedDevices".to_owned(), Value::Array(devices));
        }
        if self.all_devices {
            plist.insert("ProvisionsAllDevices".to_owned(), true.into());
        }
        if !self.certificates.is_empty() {
            let certificates =
                self.certificates.into_iter().map(Value::Data).collect();
            plist.insert(
                "DeveloperCertificates".to_owned(),
                Value::Array(certificates),
            );
        }
        let mut xml = Vec::new();
        Value::Dictionary(plist).to_writer_xml(&mut xml).unwrap();
        let content = OctetString::new(xml).unwrap();
        let signed = SignedData {
            version: cms::content_info::CmsVersion::V1,
            digest_algorithms: Default::default(),
            encap_content_info: EncapsulatedContentInfo {
                econtent_type: const_oid::db::rfc5911::ID_DATA,
                econtent: Some(der::Any::encode_from(&content).unwrap()),
            },
            certificates: None,
            crls: None,
            signer_infos: cms::signed_data::SignerInfos(Default::default()),
        };
        ContentInfo {
            content_type: const_oid::db::rfc5911::ID_SIGNED_DATA,
            content: der::Any::encode_from(&signed).unwrap(),
        }
        .to_der()
        .unwrap()
    }
}

/// A self-signed certificate for `key`.
pub fn certificate_for(key: &rsa::RsaPrivateKey) -> Vec<u8> {
    use std::str::FromStr;
    use x509_cert::builder::{Builder, CertificateBuilder, Profile};
    use x509_cert::der::Encode;
    use x509_cert::spki::SubjectPublicKeyInfoOwned;
    let signer = rsa::pkcs1v15::SigningKey::<sha2::Sha256>::new(key.clone());
    let spki =
        SubjectPublicKeyInfoOwned::from_key(key.to_public_key()).unwrap();
    let name =
        x509_cert::name::Name::from_str("CN=Test,OU=TEAM000001").unwrap();
    let validity = x509_cert::time::Validity::from_now(
        std::time::Duration::from_secs(3600),
    )
    .unwrap();
    CertificateBuilder::new(
        Profile::Root,
        x509_cert::serial_number::SerialNumber::from(7u32),
        validity,
        name,
        spki,
        &signer,
    )
    .unwrap()
    .build::<rsa::pkcs1v15::Signature>()
    .unwrap()
    .to_der()
    .unwrap()
}

/// A signing identity of `TEAM000001`, with a self-signed certificate.
pub fn identity() -> crate::SigningIdentity {
    use rsa::pkcs8::EncodePrivateKey;
    let key = rsa::RsaPrivateKey::new(&mut rand_core::OsRng, 2048).unwrap();
    crate::SigningIdentity {
        certificate: certificate_for(&key),
        key: key.to_pkcs8_der().unwrap().as_bytes().to_vec(),
        serial_number: "07".to_owned(),
        machine_id: None,
    }
}

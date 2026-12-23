//! Provisioning profiles (`.mobileprovision`): the App ID, certificates,
//! devices and entitlements a team allows, signed by Apple.

use std::time::SystemTime;

use plist::{Dictionary, Value};

#[derive(Debug, thiserror::Error)]
#[error("The provisioning profile is invalid")]
pub struct Error(#[source] apple_codesign_quick::CodeSignError);

/// A provisioning profile, with its file.
#[derive(Clone, Debug)]
pub struct Profile {
    pub data: Vec<u8>,
    pub uuid: String,
    pub name: String,
    pub team: String,
    pub team_name: String,
    pub expiration: Option<SystemTime>,
    /// UDIDs of the devices it allows, unless it allows them all.
    pub devices: Vec<String>,
    /// Whether it allows every device, as enterprise profiles do.
    pub all_devices: bool,
    /// The certificates that can sign with it, in DER.
    pub certificates: Vec<Vec<u8>>,
    pub entitlements: Dictionary,
}

impl Profile {
    pub fn parse(data: Vec<u8>) -> Result<Self, Error> {
        let profile = apple_codesign_quick::ProvisioningProfile::parse(&data)
            .map_err(Error)?;
        let plist = profile.plist();
        let string = |key| {
            plist
                .get(key)
                .and_then(Value::as_string)
                .unwrap_or_default()
                .to_owned()
        };
        let array = |key| {
            plist
                .get(key)
                .and_then(Value::as_array)
                .map(Vec::as_slice)
                .unwrap_or_default()
        };
        Ok(Self {
            uuid: string("UUID"),
            name: string("Name"),
            team: profile.team_id().to_owned(),
            team_name: string("TeamName"),
            expiration: plist
                .get("ExpirationDate")
                .and_then(Value::as_date)
                .map(SystemTime::from),
            devices: array("ProvisionedDevices")
                .iter()
                .filter_map(Value::as_string)
                .map(str::to_owned)
                .collect(),
            all_devices: plist
                .get("ProvisionsAllDevices")
                .and_then(Value::as_boolean)
                .unwrap_or(false),
            certificates: array("DeveloperCertificates")
                .iter()
                .filter_map(Value::as_data)
                .map(<[u8]>::to_vec)
                .collect(),
            entitlements: profile.entitlements().clone(),
            data,
        })
    }

    /// The bundle identifier of its App ID, from `application-identifier`
    /// (`TEAM.identifier`), which is `*` for a wildcard App ID.
    pub fn identifier(&self) -> Option<&str> {
        let application = self.entitlements.get("application-identifier")?;
        let (_, identifier) = application.as_string()?.split_once('.')?;
        Some(identifier)
    }

    /// Whether its App ID covers the bundle `identifier`.
    pub fn covers(&self, identifier: &str) -> bool {
        self.identifier()
            .is_some_and(|pattern| matches_pattern(pattern, identifier))
    }

    /// Whether it allows the device `udid`.
    pub fn allows_device(&self, udid: &str) -> bool {
        self.all_devices
            || self.devices.iter().any(|d| d.eq_ignore_ascii_case(udid))
    }

    /// Whether it has expired at `now`.
    pub fn has_expired(&self, now: SystemTime) -> bool {
        self.expiration.is_some_and(|expiration| expiration <= now)
    }
}

/// Whether `value` matches `pattern`, where `*` stands for any text, as in
/// the App IDs and entitlements of the profiles.
pub(crate) fn matches_pattern(pattern: &str, value: &str) -> bool {
    let mut parts = pattern.split('*');
    let first = parts.next().unwrap_or_default();
    let Some(mut rest) = value.strip_prefix(first) else {
        return false;
    };
    let parts: Vec<&str> = parts.collect();
    let Some((last, middle)) = parts.split_last() else {
        return rest.is_empty();
    };
    for part in middle {
        match rest.find(part) {
            Some(index) => rest = &rest[index + part.len()..],
            None => return false,
        }
    }
    rest.len() >= last.len() && rest.ends_with(last)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::testing::{ProfileFixture, profile};

    #[test]
    fn reads_the_team_and_the_entitlements() {
        let profile =
            Profile::parse(profile("TEAM", "com.example.app")).unwrap();
        assert_eq!(profile.team, "TEAM");
        assert_eq!(profile.identifier(), Some("com.example.app"));
        assert!(profile.covers("com.example.app"));
        assert!(!profile.covers("com.example.app.share"));
        assert!(profile.uuid.is_empty() && profile.devices.is_empty());
        assert!(!profile.has_expired(SystemTime::now()));
        let mut other = profile.clone();
        other.entitlements.clear();
        assert_eq!(other.identifier(), None);
        assert!(!other.covers("com.example.app"));
        assert!(Profile::parse(b"not a profile".to_vec()).is_err());
    }

    #[test]
    fn reads_the_devices_certificates_and_dates() {
        let expiration = SystemTime::UNIX_EPOCH + Duration::from_secs(1 << 30);
        let fixture = ProfileFixture {
            uuid: "UUID-1".into(),
            name: "Profile".into(),
            team_name: "Team".into(),
            expiration: Some(expiration),
            devices: vec!["00008103-00AA".into()],
            all_devices: false,
            certificates: vec![vec![1, 2, 3]],
            ..ProfileFixture::new("TEAM000001", "*")
        };
        let profile = Profile::parse(fixture.build()).unwrap();
        assert_eq!(profile.uuid, "UUID-1");
        assert_eq!(profile.name, "Profile");
        assert_eq!(profile.team_name, "Team");
        assert_eq!(profile.expiration, Some(expiration));
        assert!(profile.has_expired(expiration));
        assert!(!profile.has_expired(expiration - Duration::from_secs(1)));
        assert_eq!(profile.certificates, vec![vec![1, 2, 3]]);
        assert!(profile.allows_device("00008103-00aa"));
        assert!(!profile.allows_device("00008103-00BB"));
        assert!(profile.covers("com.anything"));

        let all = ProfileFixture {
            all_devices: true,
            ..ProfileFixture::new("TEAM000001", "*")
        };
        assert!(Profile::parse(all.build()).unwrap().allows_device("X"));
    }

    #[test]
    fn matches_patterns() {
        assert!(matches_pattern("*", ""));
        assert!(matches_pattern("*", "anything"));
        assert!(matches_pattern("a.b", "a.b"));
        assert!(!matches_pattern("a.b", "a.bc"));
        assert!(!matches_pattern("a.b", "x"));
        assert!(matches_pattern("TEAM.*", "TEAM.com.a"));
        assert!(!matches_pattern("TEAM.*", "OTHER.com.a"));
        assert!(matches_pattern("*.example.com", "www.example.com"));
        assert!(!matches_pattern("*.example.com", "example.org"));
        assert!(matches_pattern("a*b*c", "aXbYc"));
        assert!(!matches_pattern("a*b*c", "aXc"));
        assert!(!matches_pattern("ab*ba", "aba"));
    }
}

//! Provisioning profiles (`.mobileprovision`): the App ID, certificates,
//! devices and entitlements a team allows, signed by Apple.

use plist::Dictionary;

#[derive(Debug, thiserror::Error)]
#[error("The provisioning profile is invalid")]
pub struct Error(#[source] apple_codesign_quick::CodeSignError);

/// A provisioning profile, with its file.
#[derive(Clone, Debug)]
pub struct Profile {
    pub data: Vec<u8>,
    pub team: String,
    pub entitlements: Dictionary,
}

impl Profile {
    pub fn parse(data: Vec<u8>) -> Result<Self, Error> {
        let profile = apple_codesign_quick::ProvisioningProfile::parse(&data)
            .map_err(Error)?;
        Ok(Self {
            team: profile.team_id().to_owned(),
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::profile;

    #[test]
    fn reads_the_team_and_the_entitlements() {
        let profile =
            Profile::parse(profile("TEAM", "com.example.app")).unwrap();
        assert_eq!(profile.team, "TEAM");
        assert_eq!(profile.identifier(), Some("com.example.app"));
        let mut other = profile.clone();
        other.entitlements.clear();
        assert_eq!(other.identifier(), None);
        assert!(Profile::parse(b"not a profile".to_vec()).is_err());
    }
}

//! Development provisioning profiles: they allow an App ID, signed by
//! certificates, on devices.

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::transport::Resource;
use crate::{
    AppIdId, CertificateId, DeviceId, Error, ProfileId, Session, TeamId,
};

/// A provisioning profile of the team.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Profile {
    pub id: ProfileId,
    pub name: String,
    /// The `.mobileprovision` file: only given on creation.
    pub content: Option<Vec<u8>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Attributes {
    name: String,
    /// The `.mobileprovision` file, in Base64.
    profile_content: Option<String>,
}

impl From<Resource<Attributes>> for Profile {
    fn from(resource: Resource<Attributes>) -> Self {
        Self {
            id: ProfileId(resource.id),
            name: resource.attributes.name,
            content: resource
                .attributes
                .profile_content
                .and_then(|content| BASE64.decode(content).ok()),
        }
    }
}

/// What a development profile allows.
pub struct ProfileRequest<'a> {
    pub name: &'a str,
    pub app_id: &'a AppIdId,
    pub certificates: &'a [CertificateId],
    pub devices: &'a [DeviceId],
}

fn relationship<'a>(
    kind: &str,
    ids: impl Iterator<Item = &'a String>,
) -> Value {
    let data: Vec<Value> =
        ids.map(|id| json!({ "type": kind, "id": id })).collect();
    json!({ "data": data })
}

impl Session {
    /// Profiles of the team, without their content.
    pub async fn profiles(&self, team: &TeamId) -> Result<Vec<Profile>, Error> {
        let query = format!("teamId={team}&fields[profiles]=name&limit=1000");
        let resources = self.list(team, "profiles", &query).await?;
        Ok(resources.into_iter().map(Profile::from).collect())
    }

    /// Creates an iOS development profile, with its content.
    pub async fn create_profile(
        &self,
        team: &TeamId,
        request: &ProfileRequest<'_>,
    ) -> Result<Profile, Error> {
        let certificates = request.certificates.iter().map(|id| &id.0);
        let devices = request.devices.iter().map(|id| &id.0);
        let data = json!({
            "type": "profiles",
            "attributes": {
                "name": request.name,
                "profileType": "IOS_APP_DEVELOPMENT",
                "teamId": team.0,
            },
            "relationships": {
                "bundleId": {
                    "data": { "type": "bundleIds", "id": request.app_id.0 },
                },
                "certificates": relationship("certificates", certificates),
                "devices": relationship("devices", devices),
            },
        });
        Ok(self.create("profiles", data).await?.into())
    }

    pub async fn delete_profile(
        &self,
        team: &TeamId,
        id: &ProfileId,
    ) -> Result<(), Error> {
        self.delete(team, &format!("profiles/{id}")).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::FakeDeveloper;

    #[tokio::test]
    async fn creates_lists_and_deletes_profiles() {
        let server = FakeDeveloper::start().await;
        let session = server.session();
        let team = server.team();
        let request = ProfileRequest {
            name: "Sideroad com.example.app",
            app_id: &AppIdId("A1".to_owned()),
            certificates: &[CertificateId("C1".to_owned())],
            devices: &[DeviceId("D1".to_owned()), DeviceId("D2".to_owned())],
        };
        let profile = session.create_profile(&team, &request).await.unwrap();
        assert_eq!(profile.content.as_deref(), Some(&b"profile"[..]));
        let sent = server.last_created().unwrap();
        let relationships = &sent["data"]["relationships"];
        assert_eq!(relationships["bundleId"]["data"]["id"], "A1");
        assert_eq!(relationships["certificates"]["data"][0]["id"], "C1");
        assert_eq!(relationships["devices"]["data"][1]["id"], "D2");

        let profiles = session.profiles(&team).await.unwrap();
        assert_eq!(profiles.len(), 1);
        assert_eq!(profiles[0].name, "Sideroad com.example.app");

        session.delete_profile(&team, &profile.id).await.unwrap();
        assert!(session.profiles(&team).await.unwrap().is_empty());
    }
}

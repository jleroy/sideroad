use base64::{Engine, engine::general_purpose::STANDARD};
use serde::Deserialize;
use serde_json::json;

use super::{DeveloperSession, RequestType};
use crate::developer_endpoint;

use crate::Error;

impl DeveloperSession {
    /// Returns the profiles of the team, without their content.
    pub async fn v1_list_profiles(&self, team_id: &String) -> Result<Vec<Profile>, Error> {
        let endpoint = developer_endpoint!("/v1/profiles");

        let body = json!({
            "teamId": team_id,
            "urlEncodedQueryParams": format!("teamId={team_id}&fields[profiles]=name&limit=1000")
        });

        let response = self
            .v1_send_request(&endpoint, Some(body), Some(RequestType::Get))
            .await?;
        let response_data: ProfilesResponse = serde_json::from_value(response)?;

        Ok(response_data.data)
    }

    /// Creates an iOS development profile for the App ID.
    pub async fn v1_create_profile(
        &self,
        team_id: &String,
        name: &String,
        app_id_id: &String,
        certificate_ids: &[String],
        device_ids: &[String],
    ) -> Result<Profile, Error> {
        let endpoint = developer_endpoint!("/v1/profiles");

        let relationship = |kind: &str, ids: &[String]| {
            ids.iter()
                .map(|id| json!({ "type": kind, "id": id }))
                .collect::<Vec<_>>()
        };

        let body = json!({
            "data": {
                "type": "profiles",
                "attributes": {
                    "name": name,
                    "profileType": "IOS_APP_DEVELOPMENT",
                    "teamId": team_id
                },
                "relationships": {
                    "bundleId": { "data": { "type": "bundleIds", "id": app_id_id } },
                    "certificates": { "data": relationship("certificates", certificate_ids) },
                    "devices": { "data": relationship("devices", device_ids) }
                }
            }
        });

        let response = self
            .v1_send_request(&endpoint, Some(body), Some(RequestType::Post))
            .await?;
        let response_data: ProfileResponse = serde_json::from_value(response)?;

        Ok(response_data.data)
    }

    pub async fn v1_delete_profile(&self, team_id: &String, id: &String) -> Result<(), Error> {
        let endpoint = developer_endpoint!(&format!("/v1/profiles/{id}"));

        let body = json!({ "teamId": team_id });

        self.v1_send_request(&endpoint, Some(body), Some(RequestType::Delete))
            .await?;

        Ok(())
    }

    /// Creates a new profile for the App ID and returns its content. The
    /// previous profile Sideroad created for it is deleted first, so that
    /// profiles don't pile up; profiles created by other tools are kept.
    pub async fn v1_renew_profile(
        &self,
        team_id: &String,
        app_id_id: &String,
        identifier: &String,
        certificate_ids: &[String],
        device_ids: &[String],
    ) -> Result<Vec<u8>, Error> {
        let name = format!("Sideroad {identifier}");

        for profile in self.v1_list_profiles(team_id).await? {
            if profile.attributes.name == name {
                self.v1_delete_profile(team_id, &profile.id).await?;
            }
        }

        let profile = self
            .v1_create_profile(team_id, &name, app_id_id, certificate_ids, device_ids)
            .await?;

        profile.content().ok_or(Error::ProvisioningProfileMissing)
    }
}

#[derive(Deserialize, Debug)]
pub struct ProfilesResponse {
    pub data: Vec<Profile>,
}

#[derive(Deserialize, Debug)]
pub struct ProfileResponse {
    pub data: Profile,
}

#[derive(Deserialize, Debug, Clone)]
pub struct Profile {
    pub id: String,
    pub attributes: ProfileAttributes,
}

#[derive(Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ProfileAttributes {
    pub name: String,
    /// Base64-encoded .mobileprovision.
    pub profile_content: Option<String>,
}

impl Profile {
    /// The .mobileprovision content of the profile.
    pub fn content(&self) -> Option<Vec<u8>> {
        STANDARD
            .decode(self.attributes.profile_content.as_ref()?)
            .ok()
    }
}

use serde::Deserialize;
use serde_json::json;

use super::{DeveloperSession, RequestType};
use crate::developer::strip_invalid_chars;
use crate::developer_endpoint;

use crate::Error;

impl DeveloperSession {
    pub async fn v1_list_app_groups(&self, team_id: &String) -> Result<Vec<AppGroup>, Error> {
        let endpoint = developer_endpoint!("/v1/appGroups");

        let body = json!({
            "teamId": team_id,
            "urlEncodedQueryParams": format!("teamId={team_id}&limit=1000")
        });

        let response = self
            .v1_send_request(&endpoint, Some(body), Some(RequestType::Get))
            .await?;
        let response_data: AppGroupsResponse = serde_json::from_value(response)?;

        Ok(response_data.data)
    }

    pub async fn v1_add_app_group(
        &self,
        team_id: &String,
        name: &String,
        identifier: &String,
    ) -> Result<AppGroup, Error> {
        let endpoint = developer_endpoint!("/v1/appGroups");

        let body = json!({
            "data": {
                "type": "appGroups",
                "attributes": {
                    "identifier": identifier,
                    "name": strip_invalid_chars(name),
                    "teamId": team_id
                }
            }
        });

        let response = self
            .v1_send_request(&endpoint, Some(body), Some(RequestType::Post))
            .await?;
        let response_data: AppGroupResponse = serde_json::from_value(response)?;

        Ok(response_data.data)
    }

    /// Creates the app group, unless the team already has it.
    pub async fn v1_ensure_app_group(
        &self,
        team_id: &String,
        name: &String,
        identifier: &String,
    ) -> Result<AppGroup, Error> {
        let existing = self
            .v1_list_app_groups(team_id)
            .await?
            .into_iter()
            .find(|group| group.attributes.identifier == *identifier);

        match existing {
            Some(group) => Ok(group),
            None => self.v1_add_app_group(team_id, name, identifier).await,
        }
    }
}

#[derive(Deserialize, Debug)]
pub struct AppGroupsResponse {
    pub data: Vec<AppGroup>,
}

#[derive(Deserialize, Debug)]
pub struct AppGroupResponse {
    pub data: AppGroup,
}

#[derive(Deserialize, Debug, Clone)]
pub struct AppGroup {
    /// Same as the QH `applicationGroup`.
    pub id: String,
    pub attributes: AppGroupAttributes,
}

#[allow(dead_code)]
#[derive(Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct AppGroupAttributes {
    /// Such as "group.com.example.app".
    pub identifier: String,
    pub name: String,
}

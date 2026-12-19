use serde::Deserialize;
use serde_json::json;

use super::{DeveloperSession, RequestType};
use crate::developer_endpoint;

use crate::Error;

impl DeveloperSession {
    pub async fn v1_list_devices(&self, team_id: &String) -> Result<Vec<Device>, Error> {
        let endpoint = developer_endpoint!("/v1/devices");

        let body = json!({
            "teamId": team_id,
            "urlEncodedQueryParams": format!("teamId={team_id}&limit=200")
        });

        let response = self
            .v1_send_request(&endpoint, Some(body), Some(RequestType::Get))
            .await?;
        let response_data: DevicesResponse = serde_json::from_value(response)?;

        Ok(response_data.data)
    }

    pub async fn v1_add_device(
        &self,
        team_id: &String,
        device_name: &String,
        device_udid: &String,
    ) -> Result<Device, Error> {
        let endpoint = developer_endpoint!("/v1/devices");

        let body = json!({
            "data": {
                "type": "devices",
                "attributes": {
                    "name": device_name,
                    "udid": device_udid,
                    "platform": "IOS",
                    "teamId": team_id
                }
            }
        });

        let response = self
            .v1_send_request(&endpoint, Some(body), Some(RequestType::Post))
            .await?;
        let response_data: DeviceResponse = serde_json::from_value(response)?;

        Ok(response_data.data)
    }

    /// Registers the device, unless the team already has it.
    pub async fn v1_ensure_device(
        &self,
        team_id: &String,
        device_name: &String,
        device_udid: &String,
    ) -> Result<Device, Error> {
        let existing = self
            .v1_list_devices(team_id)
            .await?
            .into_iter()
            .find(|device| device.attributes.udid.eq_ignore_ascii_case(device_udid));

        match existing {
            Some(device) => Ok(device),
            None => self.v1_add_device(team_id, device_name, device_udid).await,
        }
    }
}

#[derive(Deserialize, Debug)]
pub struct DevicesResponse {
    pub data: Vec<Device>,
}

#[derive(Deserialize, Debug)]
pub struct DeviceResponse {
    pub data: Device,
}

#[derive(Deserialize, Debug, Clone)]
pub struct Device {
    pub id: String,
    pub attributes: DeviceAttributes,
}

#[allow(dead_code)]
#[derive(Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct DeviceAttributes {
    pub name: String,
    pub udid: String,
    /// Such as "IOS" or "MAC_OS".
    pub platform: String,
    /// Such as "IPHONE", "IPAD" or "MAC".
    pub device_class: Option<String>,
    /// Such as "iPad Pro (11-inch, Wifi + Cellular, 5th generation)".
    pub model: Option<String>,
    /// "ENABLED" or "DISABLED".
    pub status: String,
}

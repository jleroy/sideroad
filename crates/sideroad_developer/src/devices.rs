//! Devices registered to the team: only they can install its apps.

use std::collections::HashMap;
use std::time::SystemTime;

use serde::Deserialize;
use serde_json::json;

use crate::transport::Resource;
use crate::{DeviceId, Error, Session, TeamId};

/// A device registered to the team.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    pub id: DeviceId,
    pub name: String,
    pub udid: String,
    /// Such as "IOS" or "MAC_OS".
    pub platform: String,
    /// Such as "IPHONE", "IPAD" or "MAC".
    pub class: Option<String>,
    /// Such as "iPad Pro (11-inch, Wifi + Cellular, 5th generation)".
    pub model: Option<String>,
    pub enabled: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Attributes {
    name: String,
    udid: String,
    platform: String,
    device_class: Option<String>,
    model: Option<String>,
    /// "ENABLED" or "DISABLED".
    status: String,
}

impl From<Resource<Attributes>> for Device {
    fn from(resource: Resource<Attributes>) -> Self {
        let attributes = resource.attributes;
        Self {
            id: DeviceId(resource.id),
            name: attributes.name,
            udid: attributes.udid,
            platform: attributes.platform,
            class: attributes.device_class,
            model: attributes.model,
            enabled: attributes.status == "ENABLED",
        }
    }
}

#[derive(Deserialize)]
struct Qh65b2Devices {
    devices: Vec<Qh65b2Device>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Qh65b2Device {
    device_number: String,
    expiration_date: Option<plist::Date>,
}

impl Session {
    /// Devices of the team, disabled ones included.
    pub async fn devices(&self, team: &TeamId) -> Result<Vec<Device>, Error> {
        let query = format!("teamId={team}&limit=200");
        let resources = self.list(team, "devices", &query).await?;
        Ok(resources.into_iter().map(Device::from).collect())
    }

    /// Registers an iOS device.
    pub async fn register_device(
        &self,
        team: &TeamId,
        name: &str,
        udid: &str,
    ) -> Result<Device, Error> {
        let data = json!({
            "type": "devices",
            "attributes": {
                "name": name,
                "udid": udid,
                "platform": "IOS",
                "teamId": team.0,
            },
        });
        Ok(self.create("devices", data).await?.into())
    }

    /// When the devices of a free team expire, by lowercase UDID: only QH65B2
    /// gives these dates.
    pub async fn device_expirations(
        &self,
        team: &TeamId,
    ) -> Result<HashMap<String, SystemTime>, Error> {
        let devices: Qh65b2Devices =
            self.qh65b2("ios/listDevices.action", Some(team)).await?;
        Ok(devices
            .devices
            .into_iter()
            .filter_map(|device| {
                let date = device.expiration_date?.into();
                Some((device.device_number.to_lowercase(), date))
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use crate::testing::FakeDeveloper;

    #[tokio::test]
    async fn registers_and_lists_devices() {
        let server = FakeDeveloper::start().await;
        let session = server.session();
        let team = server.team();
        let device = session
            .register_device(&team, "iPhone", "00008030-ABC")
            .await
            .unwrap();
        assert_eq!(device.udid, "00008030-ABC");
        assert_eq!(device.platform, "IOS");
        assert!(device.enabled);
        assert_eq!(session.devices(&team).await.unwrap(), [device]);
    }

    #[tokio::test]
    async fn reads_the_expiration_dates() {
        let server = FakeDeveloper::start().await;
        let expirations =
            server.session().device_expirations(&server.team()).await;
        let expirations = expirations.unwrap();
        assert_eq!(expirations.len(), 1);
        assert!(expirations.contains_key("00008030.expiring"));
    }
}

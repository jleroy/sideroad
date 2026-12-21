//! Capabilities that an App ID can enable, such as push notifications.

use serde::Deserialize;

use crate::transport::Resource;
use crate::{Error, Session, TeamId};

/// A capability of iOS apps.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Capability {
    /// Such as `PUSH_NOTIFICATIONS`.
    pub id: String,
    /// The entitlements it grants, such as `aps-environment`.
    pub entitlements: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Attributes {
    #[serde(default)]
    entitlements: Option<Vec<Entitlement>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Entitlement {
    profile_key: String,
}

impl Session {
    /// Capabilities of iOS apps.
    pub async fn capabilities(
        &self,
        team: &TeamId,
    ) -> Result<Vec<Capability>, Error> {
        let resources: Vec<Resource<Attributes>> = self
            .list(team, "capabilities", "filter[platform]=IOS")
            .await?;
        Ok(resources
            .into_iter()
            .map(|resource| Capability {
                id: resource.id,
                entitlements: resource
                    .attributes
                    .entitlements
                    .unwrap_or_default()
                    .into_iter()
                    .map(|entitlement| entitlement.profile_key)
                    .collect(),
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::testing::FakeDeveloper;

    #[tokio::test]
    async fn lists_the_capabilities_and_their_entitlements() {
        let server = FakeDeveloper::start().await;
        server.insert(
            "capabilities",
            json!({
                "entitlements": [{ "profileKey": "aps-environment" }],
            }),
        );
        server.insert("capabilities", json!({ "entitlements": null }));
        let capabilities = server.session().capabilities(&server.team()).await;
        let capabilities = capabilities.unwrap();
        assert_eq!(capabilities[0].entitlements, ["aps-environment"]);
        assert!(capabilities[1].entitlements.is_empty());
    }
}

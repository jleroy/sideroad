//! App IDs (`bundleIds`): the bundle identifiers the team may sign.

use std::collections::HashMap;
use std::time::SystemTime;

use serde::Deserialize;
use serde_json::{Value, json};

use crate::transport::Resource;
use crate::{AppGroupId, AppIdId, Error, Session, TeamId};

/// Capability that assigns the app groups of an App ID.
const APP_GROUPS: &str = "APP_GROUPS";

/// The App IDs of a free team, which can create 10 of them every 7 days.
/// Deleted ones still count. Each one expires 7 days after its last
/// profile, so dates tell nothing about when it was created.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AppIdQuota {
    /// When each App ID expires, by bundle identifier.
    pub expirations: HashMap<String, SystemTime>,
    /// How many more App IDs the team can create now, if Apple says.
    pub available: Option<u32>,
}

/// An App ID of the team.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppId {
    pub id: AppIdId,
    /// Bundle identifier, such as `com.example.app.L8N4MTPYJG`.
    pub identifier: String,
    pub name: String,
    pub seed_id: String,
    pub wildcard: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Attributes {
    identifier: String,
    name: String,
    seed_id: String,
    #[serde(default)]
    wildcard: bool,
}

impl From<Resource<Attributes>> for AppId {
    fn from(resource: Resource<Attributes>) -> Self {
        Self {
            id: AppIdId(resource.id),
            identifier: resource.attributes.identifier,
            name: resource.attributes.name,
            seed_id: resource.attributes.seed_id,
            wildcard: resource.attributes.wildcard,
        }
    }
}

/// Name accepted by Apple: letters only. Apple refuses the others, and an
/// empty name.
pub(crate) fn letters_only(name: &str) -> String {
    let name: String = name.chars().filter(char::is_ascii_alphabetic).collect();
    if name.is_empty() {
        "App".to_owned()
    } else {
        name
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Qh65b2AppIds {
    app_ids: Vec<Qh65b2AppId>,
    available_quantity: Option<u32>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Qh65b2AppId {
    identifier: String,
    expiration_date: Option<plist::Date>,
}

impl Session {
    /// App IDs of the team.
    pub async fn app_ids(&self, team: &TeamId) -> Result<Vec<AppId>, Error> {
        let query = format!("teamId={team}&limit=1000");
        let resources = self.list(team, "bundleIds", &query).await?;
        Ok(resources.into_iter().map(AppId::from).collect())
    }

    /// The App ID of this bundle identifier, if the team has it.
    pub async fn find_app_id(
        &self,
        team: &TeamId,
        identifier: &str,
    ) -> Result<Option<AppId>, Error> {
        let query = format!("teamId={team}&filter[identifier]={identifier}");
        let resources = self.list(team, "bundleIds", &query).await?;
        // The filter also matches longer identifiers.
        Ok(resources
            .into_iter()
            .map(AppId::from)
            .find(|app_id| app_id.identifier == identifier))
    }

    /// Registers an App ID: free teams may register 10 every 7 days (error
    /// 9120).
    pub async fn create_app_id(
        &self,
        team: &TeamId,
        name: &str,
        identifier: &str,
    ) -> Result<AppId, Error> {
        let data = json!({
            "type": "bundleIds",
            "attributes": {
                "identifier": identifier,
                "name": letters_only(name),
                "platform": "IOS",
                "seedId": team.0,
                "teamId": team.0,
            },
        });
        Ok(self.create("bundleIds", data).await?.into())
    }

    pub async fn delete_app_id(
        &self,
        team: &TeamId,
        id: &AppIdId,
    ) -> Result<(), Error> {
        self.delete(team, &format!("bundleIds/{id}")).await
    }

    /// Enables these capabilities (such as `PUSH_NOTIFICATIONS`) on the App
    /// ID, and assigns it these app groups.
    pub async fn set_capabilities(
        &self,
        team: &TeamId,
        app_id: &AppId,
        capabilities: &[String],
        app_groups: &[AppGroupId],
    ) -> Result<(), Error> {
        let mut capabilities = capabilities.to_vec();
        // The app groups are assigned through their capability.
        if !app_groups.is_empty()
            && !capabilities.iter().any(|c| c == APP_GROUPS)
        {
            capabilities.push(APP_GROUPS.to_owned());
        }
        let capabilities: Vec<Value> = capabilities
            .iter()
            .map(|capability| {
                let mut relationships = json!({
                    "capability": {
                        "data": { "type": "capabilities", "id": capability },
                    },
                });
                if capability == APP_GROUPS {
                    let groups: Vec<Value> = app_groups
                        .iter()
                        .map(|id| json!({ "type": "appGroups", "id": id.0 }))
                        .collect();
                    relationships["appGroups"] = json!({ "data": groups });
                }
                json!({
                    "type": "bundleIdCapabilities",
                    "attributes": { "enabled": true, "settings": [] },
                    "relationships": relationships,
                })
            })
            .collect();
        let data = json!({
            "type": "bundleIds",
            "id": app_id.id.0,
            "attributes": {
                "identifier": app_id.identifier,
                "seedId": app_id.seed_id,
                "teamId": team.0,
                "name": app_id.name,
                "wildcard": app_id.wildcard,
            },
            "relationships": {
                "bundleIdCapabilities": { "data": capabilities },
            },
        });
        self.update(&format!("bundleIds/{}", app_id.id), data).await
    }

    /// What QH65B2 alone tells about the App IDs of a free team: when they
    /// expire, and how many more it can register.
    pub async fn app_id_quota(
        &self,
        team: &TeamId,
    ) -> Result<AppIdQuota, Error> {
        let app_ids: Qh65b2AppIds =
            self.qh65b2("ios/listAppIds.action", Some(team)).await?;
        let expirations = app_ids
            .app_ids
            .into_iter()
            .filter_map(|app_id| {
                Some((app_id.identifier, app_id.expiration_date?.into()))
            })
            .collect();
        Ok(AppIdQuota {
            expirations,
            available: app_ids.available_quantity,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::FakeDeveloper;

    #[test]
    fn keeps_only_letters_in_names() {
        assert_eq!(letters_only("My App 2"), "MyApp");
        assert_eq!(letters_only("2048"), "App");
    }

    #[tokio::test]
    async fn creates_finds_and_deletes_app_ids() {
        let server = FakeDeveloper::start().await;
        let session = server.session();
        let team = server.team();
        let app_id = session
            .create_app_id(&team, "My App!", "com.example.app")
            .await
            .unwrap();
        assert_eq!(app_id.name, "MyApp");
        assert_eq!(app_id.seed_id, team.0);
        session
            .create_app_id(&team, "Ext", "com.example.app.ext")
            .await
            .unwrap();

        let found = session.find_app_id(&team, "com.example.app").await;
        assert_eq!(found.unwrap(), Some(app_id.clone()));
        let missing = session.find_app_id(&team, "com.example.other").await;
        assert_eq!(missing.unwrap(), None);

        session.delete_app_id(&team, &app_id.id).await.unwrap();
        let app_ids = session.app_ids(&team).await.unwrap();
        let identifiers: Vec<_> =
            app_ids.iter().map(|a| a.identifier.as_str()).collect();
        assert_eq!(identifiers, ["com.example.app.ext"]);
    }

    #[tokio::test]
    async fn reads_every_page() {
        let server = FakeDeveloper::start().await;
        server.set_page_size(2);
        let session = server.session();
        let team = server.team();
        for i in 0..5 {
            let identifier = format!("com.example.app{i}");
            session
                .create_app_id(&team, "App", &identifier)
                .await
                .unwrap();
        }
        assert_eq!(session.app_ids(&team).await.unwrap().len(), 5);
        assert_eq!(server.list_requests(), 3);
    }

    #[tokio::test]
    async fn sets_the_capabilities_and_the_app_groups() {
        let server = FakeDeveloper::start().await;
        let session = server.session();
        let team = server.team();
        let app_id = session
            .create_app_id(&team, "App", "com.example.app")
            .await
            .unwrap();
        let groups = [AppGroupId("G1".to_owned())];
        let push = ["PUSH_NOTIFICATIONS".to_owned()];
        session
            .set_capabilities(&team, &app_id, &push, &groups)
            .await
            .unwrap();
        let update = server.last_update().unwrap();
        let capabilities =
            &update["data"]["relationships"]["bundleIdCapabilities"]["data"];
        let ids: Vec<_> = capabilities
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["relationships"]["capability"]["data"]["id"].clone())
            .collect();
        assert_eq!(ids, [json!("PUSH_NOTIFICATIONS"), json!(APP_GROUPS)]);
        assert_eq!(
            capabilities[1]["relationships"]["appGroups"]["data"][0]["id"],
            "G1"
        );

        // Without groups, the capability isn't added.
        session
            .set_capabilities(&team, &app_id, &push, &[])
            .await
            .unwrap();
        let update = server.last_update().unwrap();
        let capabilities =
            &update["data"]["relationships"]["bundleIdCapabilities"]["data"];
        assert_eq!(capabilities.as_array().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn reads_the_quota() {
        let server = FakeDeveloper::start().await;
        let quota = server.session().app_id_quota(&server.team()).await;
        let quota = quota.unwrap();
        assert_eq!(quota.expirations.len(), 1);
        assert!(quota.expirations.contains_key("com.example.expiring"));
        assert_eq!(quota.available, Some(3));
    }
}

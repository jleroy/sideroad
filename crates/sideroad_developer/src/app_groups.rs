//! App groups: containers that apps of the team share.

use serde::Deserialize;
use serde_json::json;

use crate::app_ids::letters_only;
use crate::transport::Resource;
use crate::{AppGroupId, Error, Session, TeamId};

/// An app group of the team.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppGroup {
    pub id: AppGroupId,
    /// Such as `group.com.example.app`.
    pub identifier: String,
    pub name: String,
}

#[derive(Deserialize)]
struct Attributes {
    identifier: String,
    name: String,
}

impl From<Resource<Attributes>> for AppGroup {
    fn from(resource: Resource<Attributes>) -> Self {
        Self {
            id: AppGroupId(resource.id),
            identifier: resource.attributes.identifier,
            name: resource.attributes.name,
        }
    }
}

impl Session {
    pub async fn app_groups(
        &self,
        team: &TeamId,
    ) -> Result<Vec<AppGroup>, Error> {
        let query = format!("teamId={team}&limit=1000");
        let resources = self.list(team, "appGroups", &query).await?;
        Ok(resources.into_iter().map(AppGroup::from).collect())
    }

    /// Registers an app group. Apple accepts only letters in `name`: the
    /// others are removed.
    pub async fn create_app_group(
        &self,
        team: &TeamId,
        name: &str,
        identifier: &str,
    ) -> Result<AppGroup, Error> {
        let data = json!({
            "type": "appGroups",
            "attributes": {
                "identifier": identifier,
                "name": letters_only(name),
                "teamId": team.0,
            },
        });
        Ok(self.create("appGroups", data).await?.into())
    }
}

#[cfg(test)]
mod tests {
    use crate::testing::FakeDeveloper;

    #[tokio::test]
    async fn creates_and_lists_app_groups() {
        let server = FakeDeveloper::start().await;
        let session = server.session();
        let team = server.team();
        let group = session
            .create_app_group(&team, "My Group 1", "group.com.example")
            .await
            .unwrap();
        assert_eq!(group.name, "MyGroup");
        assert_eq!(session.app_groups(&team).await.unwrap(), [group]);
    }
}

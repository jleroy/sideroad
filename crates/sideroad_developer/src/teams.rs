//! Teams of the account: only QH65B2 lists them.

use serde::Deserialize;

use crate::{Error, Session, TeamId};

/// A team the account belongs to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Team {
    pub id: TeamId,
    pub name: String,
    /// Such as "Individual" or "Company".
    pub kind: String,
    /// Whether it is the team of a free account: limited to 10 App IDs every
    /// 7 days, and to 3 apps per device.
    pub is_free: bool,
}

#[derive(Deserialize)]
struct Teams {
    teams: Vec<RawTeam>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawTeam {
    team_id: String,
    name: String,
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    memberships: Vec<Membership>,
}

#[derive(Deserialize)]
struct Membership {
    /// Such as "Xcode Free Provisioning Program".
    name: Option<String>,
}

impl RawTeam {
    /// An individual team whose only membership is the free program:
    /// Apple's `xcodeFreeOnly` is false for these teams.
    fn is_free(&self) -> bool {
        self.kind == "Individual"
            && matches!(self.memberships.as_slice(), [membership]
            if membership.name.as_deref().is_some_and(|name| {
                name.to_lowercase().contains("free")
            }))
    }
}

impl Session {
    /// Teams of the account, in Apple's order.
    pub async fn teams(&self) -> Result<Vec<Team>, Error> {
        let teams: Teams = self.qh65b2("listTeams.action", None).await?;
        Ok(teams
            .teams
            .into_iter()
            .map(|team| Team {
                is_free: team.is_free(),
                id: TeamId(team.team_id),
                name: team.name,
                kind: team.kind,
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use crate::testing::FakeDeveloper;

    #[tokio::test]
    async fn lists_the_teams_and_recognizes_free_ones() {
        let server = FakeDeveloper::start().await;
        let teams = server.session().teams().await.unwrap();
        let summary: Vec<_> = teams
            .iter()
            .map(|team| (team.id.0.as_str(), team.name.as_str(), team.is_free))
            .collect();
        assert_eq!(
            summary,
            [
                ("FREE000001", "Jane Doe", true),
                ("PAID000001", "Jane Doe", false),
                ("COMP000001", "Example Inc.", false),
            ]
        );
        assert_eq!(teams[2].kind, "Company");
    }
}

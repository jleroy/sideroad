use serde::{Deserialize, Serialize};

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct GsaAccount {
    /// Canonical name of the account (`acname`), shown to the user.
    email: String,
    first_name: String,
    /// Identifier of the account for Apple, saved as its key in the store.
    #[serde(skip)]
    adsid: String,
    xcode_gs_token: String,
    /// Team used for signing; empty until one is chosen.
    #[serde(default)]
    selected_team_id: String,
    /// Teams of the account, saved at sign-in so they can be shown without
    /// asking Apple, in Apple's order.
    #[serde(default, with = "teams_by_id")]
    teams: Vec<GsaTeam>,
}

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, Eq)]
pub struct GsaTeam {
    /// Saved as the key of the team.
    #[serde(skip)]
    pub team_id: String,
    pub name: String,
    /// Whether it is the free team of a free account; `None` for teams saved
    /// before this was.
    #[serde(default)]
    pub is_free: Option<bool>,
}

/// Saves the teams as an object keyed by team ID, keeping their order.
mod teams_by_id {
    use serde::de::{MapAccess, Visitor};
    use serde::ser::SerializeMap;
    use serde::{Deserializer, Serializer};

    use super::GsaTeam;

    pub fn serialize<S: Serializer>(teams: &[GsaTeam], serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(teams.len()))?;
        for team in teams {
            map.serialize_entry(&team.team_id, team)?;
        }
        map.end()
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Vec<GsaTeam>, D::Error> {
        struct TeamsVisitor;

        impl<'de> Visitor<'de> for TeamsVisitor {
            type Value = Vec<GsaTeam>;

            fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
                formatter.write_str("teams keyed by team ID")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut teams = Vec::new();
                while let Some((team_id, mut team)) = map.next_entry::<String, GsaTeam>()? {
                    team.team_id = team_id;
                    teams.push(team);
                }
                Ok(teams)
            }
        }

        deserializer.deserialize_map(TeamsVisitor)
    }
}

impl From<&sideroad_core::developer::qh::teams::Team> for GsaTeam {
    fn from(team: &sideroad_core::developer::qh::teams::Team) -> Self {
        GsaTeam {
            team_id: team.team_id.clone(),
            name: team.name.clone(),
            is_free: Some(team.is_free()),
        }
    }
}

impl GsaAccount {
    pub fn new(
        email: String,
        first_name: String,
        adsid: String,
        xcode_gs_token: String,
        selected_team_id: String,
    ) -> Self {
        GsaAccount {
            email,
            first_name,
            adsid,
            xcode_gs_token,
            selected_team_id,
            teams: Vec::new(),
        }
    }
    pub fn email(&self) -> &String {
        &self.email
    }
    pub fn first_name(&self) -> &String {
        &self.first_name
    }
    pub fn adsid(&self) -> &String {
        &self.adsid
    }
    pub(crate) fn set_adsid(&mut self, adsid: String) {
        self.adsid = adsid;
    }
    pub fn xcode_gs_token(&self) -> &String {
        &self.xcode_gs_token
    }
    pub fn selected_team_id(&self) -> &String {
        &self.selected_team_id
    }
    pub fn set_selected_team_id(&mut self, team_id: String) {
        self.selected_team_id = team_id;
    }
    pub fn teams(&self) -> &[GsaTeam] {
        &self.teams
    }
    pub fn set_teams(&mut self, teams: Vec<GsaTeam>) {
        self.teams = teams;
    }
}

/// Makes the account to save once signed in, named after its canonical name
/// whatever was typed to sign in.
pub async fn account_from_session(
    account: sideroad_core::auth::Account,
) -> Result<GsaAccount, sideroad_core::Error> {
    let email = account
        .get_account_name()
        .ok_or(sideroad_core::Error::AccountNameMissing)?;
    let first_name = account.get_name().0;
    let s = sideroad_core::developer::DeveloperSession::using_account(account).await?;
    let teams_response = s.qh_list_teams().await?;
    let adsid = s.adsid().clone();
    let xcode_gs_token = s.xcode_gs_token().clone();

    let team_id = if teams_response.teams.is_empty() {
        "".to_string()
    } else {
        teams_response.teams[0].team_id.clone()
    };

    let mut account = GsaAccount::new(email, first_name, adsid, xcode_gs_token, team_id);
    account.set_teams(teams_response.teams.iter().map(GsaTeam::from).collect());
    Ok(account)
}

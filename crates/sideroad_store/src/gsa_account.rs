use serde::{Deserialize, Serialize};

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct GsaAccount {
    email: String,
    first_name: String,
    adsid: String,
    xcode_gs_token: String,
    #[serde(default)]
    team_id: String,
    /// Teams of the account, saved at sign-in so they can be shown without
    /// asking Apple.
    #[serde(default)]
    teams: Vec<GsaTeam>,
}

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, Eq)]
pub struct GsaTeam {
    pub team_id: String,
    pub name: String,
    /// Whether it is the free team of a free account; `None` for teams saved
    /// before this was.
    #[serde(default)]
    pub is_free: Option<bool>,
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
        team_id: String,
    ) -> Self {
        GsaAccount {
            email,
            first_name,
            adsid,
            xcode_gs_token,
            team_id,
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
    pub fn xcode_gs_token(&self) -> &String {
        &self.xcode_gs_token
    }
    pub fn team_id(&self) -> &String {
        &self.team_id
    }
    pub fn set_team_id(&mut self, team_id: String) {
        self.team_id = team_id;
    }
    pub fn teams(&self) -> &[GsaTeam] {
        &self.teams
    }
    pub fn set_teams(&mut self, teams: Vec<GsaTeam>) {
        self.teams = teams;
    }
}

pub async fn account_from_session(
    email: String,
    account: sideroad_core::auth::Account,
) -> Result<GsaAccount, sideroad_core::Error> {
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

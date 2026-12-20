use std::collections::HashMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use sideroad_core::Error;

use crate::{GsaAccount, GsaTeam};

#[derive(Debug, Serialize, Deserialize, Default, Clone)]
pub struct AccountStore {
    /// Account used to sign apps.
    selected_account_id: Option<String>, // adsid
    accounts: HashMap<String, GsaAccount>, // adsid -> GsaAccount
    #[serde(skip)]
    path: Option<PathBuf>,
}

impl AccountStore {
    pub async fn load(path: &Option<PathBuf>) -> Result<Self, Error> {
        if let Some(path) = path {
            let mut settings = if !path.exists() {
                Self::default()
            } else {
                let contents = tokio::fs::read_to_string(path).await?;
                serde_json::from_str(&contents)?
            };
            settings.restore_ids();
            settings.path = Some(path.clone());
            Ok(settings)
        } else {
            Ok(Self::default())
        }
    }

    pub fn load_sync(path: &Option<PathBuf>) -> Result<Self, Error> {
        if let Some(path) = path {
            let mut settings = if !path.exists() {
                Self::default()
            } else {
                let contents = std::fs::read_to_string(path)?;
                serde_json::from_str(&contents)?
            };
            settings.restore_ids();
            settings.path = Some(path.clone());
            Ok(settings)
        } else {
            Ok(Self::default())
        }
    }

    /// Gives back each account its identifier, saved only as its key.
    fn restore_ids(&mut self) {
        for (id, account) in &mut self.accounts {
            account.set_adsid(id.clone());
        }
    }

    pub async fn save(&self) -> Result<(), Error> {
        if let Some(path) = &self.path {
            if let Some(parent) = path.parent() {
                tokio::fs::create_dir_all(parent).await?;
            }

            tokio::fs::write(path, serde_json::to_string_pretty(self)?).await?;
        }
        Ok(())
    }

    pub fn save_sync(&self) -> Result<(), Error> {
        if let Some(path) = &self.path {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }

            std::fs::write(path, serde_json::to_string_pretty(self)?)?;
        }
        Ok(())
    }

    pub fn accounts(&self) -> &HashMap<String, GsaAccount> {
        &self.accounts
    }

    pub fn path(&self) -> Option<PathBuf> {
        self.path.clone()
    }

    pub fn get_account(&self, id: &str) -> Option<&GsaAccount> {
        self.accounts.get(id)
    }

    pub async fn accounts_add(&mut self, account: GsaAccount) -> Result<(), Error> {
        let id = account.adsid().clone();
        self.accounts.insert(id.clone(), account);
        self.selected_account_id = Some(id);
        self.save().await
    }

    pub fn accounts_add_sync(&mut self, account: GsaAccount) -> Result<(), Error> {
        let id = account.adsid().clone();
        self.accounts.insert(id.clone(), account);
        self.selected_account_id = Some(id);
        self.save_sync()
    }

    pub async fn accounts_remove(&mut self, id: &str) -> Result<(), Error> {
        self.accounts.remove(id);
        if self.selected_account_id.as_ref() == Some(&id.to_string()) {
            self.selected_account_id = None;
        }
        self.save().await
    }

    pub fn accounts_remove_sync(&mut self, id: &str) -> Result<(), Error> {
        self.accounts.remove(id);
        if self.selected_account_id.as_ref() == Some(&id.to_string()) {
            self.selected_account_id = None;
        }
        self.save_sync()
    }

    pub async fn account_select(&mut self, id: &str) -> Result<(), Error> {
        if self.accounts.contains_key(id) {
            self.selected_account_id = Some(id.to_string());
            self.save().await
        } else {
            Err(Error::Parse) // we need better errors
        }
    }

    pub fn account_select_sync(&mut self, id: &str) -> Result<(), Error> {
        if self.accounts.contains_key(id) {
            self.selected_account_id = Some(id.to_string());
            self.save_sync()
        } else {
            Err(Error::Parse) // we need better errors
        }
    }

    pub fn selected_account(&self) -> Option<&GsaAccount> {
        if let Some(id) = &self.selected_account_id {
            self.accounts.get(id)
        } else {
            None
        }
    }

    pub async fn accounts_add_from_session(
        &mut self,
        email: String,
        account: sideroad_core::auth::Account,
    ) -> Result<(), Error> {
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

        self.accounts_add(account).await?;

        Ok(())
    }

    pub async fn update_account_team(&mut self, id: &str, team_id: String) -> Result<(), Error> {
        if let Some(account) = self.accounts.get_mut(id) {
            account.set_selected_team_id(team_id);
            self.save().await
        } else {
            Err(Error::Parse)
        }
    }

    pub fn update_account_team_sync(&mut self, id: &str, team_id: String) -> Result<(), Error> {
        if let Some(account) = self.accounts.get_mut(id) {
            account.set_selected_team_id(team_id);
            self.save_sync()
        } else {
            Err(Error::Parse)
        }
    }

    pub fn update_account_teams_sync(
        &mut self,
        id: &str,
        teams: Vec<GsaTeam>,
    ) -> Result<(), Error> {
        if let Some(account) = self.accounts.get_mut(id) {
            account.set_teams(teams);
            self.save_sync()
        } else {
            Err(Error::Parse)
        }
    }
}

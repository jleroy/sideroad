use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use sideroad_core::auth::{Account, TwoFactorAction, TwoFactorMethod, TwoFactorRequest};
use sideroad_core::developer::DeveloperSession;
use sideroad_core::{AnisetteConfiguration, CertificateIdentity};
use sideroad_store::{AccountStore, GsaAccount, get_data_path};

use crate::error::{Result, SideroadError};
use crate::runtime;

/// Serializes the changes to `accounts.json`.
static STORE_LOCK: Mutex<()> = Mutex::new(());

fn load_store() -> Result<AccountStore> {
    let path = get_data_path().join("accounts.json");
    Ok(AccountStore::load_sync(&Some(path))?)
}

fn update_store(change: impl FnOnce(&mut AccountStore) -> Result<()>) -> Result<()> {
    let _guard = STORE_LOCK.lock().unwrap();
    let mut store = load_store()?;
    change(&mut store)
}

pub(crate) fn gsa_account(email: &str) -> Result<GsaAccount> {
    load_store()?
        .get_account(email)
        .cloned()
        .ok_or(SideroadError::AccountNotFound)
}

pub(crate) fn selected_account() -> Result<GsaAccount> {
    load_store()?
        .selected_account()
        .cloned()
        .ok_or_else(|| SideroadError::failed("Add an Apple Account in the settings first."))
}

fn anisette_configuration() -> AnisetteConfiguration {
    AnisetteConfiguration::default().set_configuration_path(get_data_path())
}

/// Opens a developer session and returns it with the team to use: the one
/// chosen in the settings, or else the first team of the account.
pub(crate) async fn developer_session(
    account: &GsaAccount,
) -> Result<(DeveloperSession, String)> {
    let session = DeveloperSession::new(
        account.adsid().clone(),
        account.xcode_gs_token().clone(),
        anisette_configuration(),
    )
    .await?;

    let teams = session.qh_list_teams().await?.teams;
    let Some(first_team) = teams.first() else {
        return Err(SideroadError::failed("This account has no team."));
    };

    let team_id = account.team_id();
    if team_id.is_empty() {
        return Ok((session, first_team.team_id.clone()));
    }
    if !teams.iter().any(|t| &t.team_id == team_id) {
        return Err(SideroadError::failed(format!(
            "The team {team_id} is no longer available. Choose another team in the settings."
        )));
    }
    Ok((session, team_id.clone()))
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct AccountInfo {
    pub email: String,
    pub first_name: String,
    /// Team used for signing; empty until one is chosen.
    pub team_id: String,
    /// Whether this account is used to sign apps.
    pub is_selected: bool,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct TeamInfo {
    pub id: String,
    pub name: String,
}

/// Returns the saved accounts, sorted by email address.
#[uniffi::export]
pub fn accounts() -> Result<Vec<AccountInfo>> {
    let store = load_store()?;
    let selected = store.selected_account().map(|a| a.email().clone());

    let mut accounts: Vec<_> = store
        .accounts()
        .values()
        .map(|a| AccountInfo {
            email: a.email().clone(),
            first_name: a.first_name().clone(),
            team_id: a.team_id().clone(),
            is_selected: selected.as_ref() == Some(a.email()),
        })
        .collect();
    accounts.sort_by(|a, b| a.email.cmp(&b.email));
    Ok(accounts)
}

/// Uses this account to sign apps.
#[uniffi::export]
pub fn select_account(email: String) -> Result<()> {
    update_store(|store| {
        store
            .account_select_sync(&email)
            .map_err(|_| SideroadError::AccountNotFound)
    })
}

/// Removes the account from this Mac.
#[uniffi::export]
pub fn remove_account(email: String) -> Result<()> {
    update_store(|store| Ok(store.accounts_remove_sync(&email)?))
}

/// Returns the teams the account belongs to.
#[uniffi::export]
pub async fn teams(email: String) -> Result<Vec<TeamInfo>> {
    let account = gsa_account(&email)?;
    runtime::spawn(async move {
        let session = DeveloperSession::new(
            account.adsid().clone(),
            account.xcode_gs_token().clone(),
            anisette_configuration(),
        )
        .await?;
        let teams = session.qh_list_teams().await?.teams;
        Ok(teams
            .into_iter()
            .map(|t| TeamInfo {
                id: t.team_id,
                name: t.name,
            })
            .collect())
    })
    .await
}

/// Chooses the team used to sign apps with this account.
#[uniffi::export]
pub fn set_team(email: String, team_id: String) -> Result<()> {
    update_store(|store| {
        store
            .update_account_team_sync(&email, team_id)
            .map_err(|_| SideroadError::AccountNotFound)
    })
}

/// Deletes the anisette data, so that a new identity is provisioned at the
/// next sign-in.
#[uniffi::export]
pub fn reset_anisette_data() -> Result<()> {
    let path = get_data_path().join("state.plist");
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
    }
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct TrustedPhoneNumber {
    pub id: u32,
    /// Last two digits of the number, to tell the numbers apart.
    pub last_digits: String,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct TwoFactorPromptInfo {
    /// Whether the code was sent by SMS rather than to trusted devices.
    pub by_sms: bool,
    /// Numbers the code can be sent to by SMS.
    pub phone_numbers: Vec<TrustedPhoneNumber>,
}

#[derive(Debug, Clone, uniffi::Enum)]
pub enum TwoFactorAnswer {
    /// Verifies this code.
    Code { code: String },
    /// Sends a new code by SMS to this number, then asks again.
    SendSms { phone_number_id: u32 },
    /// Stops signing in.
    Cancel,
}

/// Asks the user for the two-factor authentication code.
#[uniffi::export(with_foreign)]
#[async_trait::async_trait]
pub trait TwoFactorPrompt: Send + Sync {
    /// Called each time a code is needed, including after a wrong code.
    async fn request_code(&self, info: TwoFactorPromptInfo) -> TwoFactorAnswer;
}

/// Signs in to an Apple Account and saves it, selected for signing.
#[uniffi::export]
pub async fn sign_in(
    email: String,
    password: String,
    prompt: Arc<dyn TwoFactorPrompt>,
) -> Result<AccountInfo> {
    runtime::spawn_blocking(move || async move {
        let cancelled = AtomicBool::new(false);

        let result = Account::login(
            || Ok((email.clone(), password.clone())),
            |request: TwoFactorRequest| {
                let info = TwoFactorPromptInfo {
                    by_sms: request.method == TwoFactorMethod::Sms,
                    phone_numbers: request
                        .trusted_phone_numbers
                        .iter()
                        .map(|p| TrustedPhoneNumber {
                            id: p.id,
                            last_digits: p.last_two_digits.clone(),
                        })
                        .collect(),
                };
                match runtime::wait_for(prompt.request_code(info)) {
                    TwoFactorAnswer::Code { code } => Ok(TwoFactorAction::SubmitCode(code)),
                    TwoFactorAnswer::SendSms { phone_number_id } => {
                        Ok(TwoFactorAction::SendSms(phone_number_id))
                    }
                    TwoFactorAnswer::Cancel => {
                        cancelled.store(true, Ordering::Relaxed);
                        Err("cancelled".to_string())
                    }
                }
            },
            anisette_configuration(),
        )
        .await;

        let account = match result {
            Ok(account) => account,
            Err(_) if cancelled.load(Ordering::Relaxed) => return Err(SideroadError::Cancelled),
            Err(e) => return Err(e.into()),
        };

        let gsa = sideroad_store::account_from_session(email.clone(), account).await?;
        let info = AccountInfo {
            email: gsa.email().clone(),
            first_name: gsa.first_name().clone(),
            team_id: gsa.team_id().clone(),
            is_selected: true,
        };
        update_store(|store| Ok(store.accounts_add_sync(gsa)?))?;
        Ok(info)
    })
    .await
}

/// Asks the user whether the development certificate may be revoked and
/// replaced, when no usable one is left.
#[uniffi::export(with_foreign)]
#[async_trait::async_trait]
pub trait CertificateResetConfirmation: Send + Sync {
    /// Returns `true` to reset the certificate.
    async fn confirm_certificate_reset(&self) -> bool;
}

/// Gets the signing certificate of the account, creating it if needed, and
/// returns it as a PKCS#12 file without password (for SideStore, Feather…).
#[uniffi::export]
pub async fn export_certificate(
    email: String,
    confirmation: Arc<dyn CertificateResetConfirmation>,
) -> Result<Vec<u8>> {
    let account = gsa_account(&email)?;
    runtime::spawn_blocking(move || async move {
        let (session, team_id) = developer_session(&account).await?;
        let mut confirm = || runtime::wait_for(confirmation.confirm_certificate_reset());
        let identity = CertificateIdentity::new_with_session(
            &session,
            get_data_path(),
            None,
            &team_id,
            true,
            Some(&mut confirm),
        )
        .await?;

        identity
            .p12_data
            .ok_or_else(|| SideroadError::failed("The certificate could not be exported."))
    })
    .await
}

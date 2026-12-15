use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use sideroad_core::auth::{Account, TwoFactorAction, TwoFactorMethod, TwoFactorRequest};
use sideroad_core::developer::DeveloperSession;
use sideroad_core::{AnisetteConfiguration, CertificateIdentity};
use sideroad_store::{AccountStore, GsaAccount, GsaTeam, Settings, get_data_path};

use crate::devices::DeviceKind;
use crate::error::{Result, SideroadError};
use crate::runtime;

/// Serializes the changes to `accounts.json` and `settings.json`.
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
        .ok_or(SideroadError::NoAccount)
}

fn load_settings() -> Result<Settings> {
    Ok(Settings::load_sync(&get_data_path().join("settings.json"))?)
}

fn anisette_configuration() -> AnisetteConfiguration {
    let configuration = AnisetteConfiguration::default().set_configuration_path(get_data_path());
    match load_settings()
        .ok()
        .and_then(|s| s.anisette_server().map(str::to_owned))
    {
        Some(server) => configuration.set_anisette_url_v3(server),
        None => configuration,
    }
}

/// Address of the anisette server used when none is chosen.
#[uniffi::export]
pub fn default_anisette_server() -> String {
    AnisetteConfiguration::default()
        .anisette_url_v3()
        .to_owned()
}

/// Address of the chosen anisette server, or `None` for the default one.
#[uniffi::export]
pub fn anisette_server() -> Result<Option<String>> {
    Ok(load_settings()?.anisette_server().map(str::to_owned))
}

/// Chooses the anisette server; `None` or an empty address uses the
/// default one.
#[uniffi::export]
pub fn set_anisette_server(server: Option<String>) -> Result<()> {
    let server = server
        .map(|s| s.trim().trim_end_matches('/').to_owned())
        .filter(|s| !s.is_empty());
    if let Some(server) = &server {
        let valid = server
            .strip_prefix("https://")
            .or_else(|| server.strip_prefix("http://"))
            .is_some_and(|host| !host.is_empty() && !host.contains(char::is_whitespace));
        if !valid {
            return Err(SideroadError::failed(
                "Enter an address that starts with https://.",
            ));
        }
    }
    let _guard = STORE_LOCK.lock().unwrap();
    Ok(load_settings()?.set_anisette_server_sync(server)?)
}

async fn open_session(account: &GsaAccount) -> Result<DeveloperSession> {
    Ok(DeveloperSession::new(
        account.adsid().clone(),
        account.xcode_gs_token().clone(),
        anisette_configuration(),
    )
    .await?)
}

/// Opens a developer session and returns it with the team to use: the
/// chosen one, or else the first team of the account.
pub(crate) async fn developer_session(account: &GsaAccount) -> Result<(DeveloperSession, String)> {
    let session = open_session(account).await?;

    let teams = session.qh_list_teams().await?.teams;

    // Keep the saved teams up to date for the team menu.
    let saved: Vec<GsaTeam> = teams.iter().map(GsaTeam::from).collect();
    if saved != account.teams() {
        let email = account.email();
        if let Err(e) = update_store(|store| Ok(store.update_account_teams_sync(email, saved)?)) {
            log::warn!("Cannot save the teams of {email}: {e}");
        }
    }

    let Some(first_team) = teams.first() else {
        return Err(SideroadError::failed("This account has no team."));
    };

    let team_id = account.team_id();
    if team_id.is_empty() {
        return Ok((session, first_team.team_id.clone()));
    }
    if !teams.iter().any(|t| &t.team_id == team_id) {
        return Err(SideroadError::failed(format!(
            "The team {team_id} is no longer available. Choose another team."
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
    /// Teams of the account, as saved at sign-in or at the last refresh.
    pub teams: Vec<TeamInfo>,
    /// Whether this account is used to sign apps.
    pub is_selected: bool,
}

impl AccountInfo {
    fn new(account: &GsaAccount, is_selected: bool) -> Self {
        AccountInfo {
            email: account.email().clone(),
            first_name: account.first_name().clone(),
            team_id: account.team_id().clone(),
            teams: account.teams().iter().map(TeamInfo::from).collect(),
            is_selected,
        }
    }
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct TeamInfo {
    pub id: String,
    pub name: String,
    /// Whether it is the free team of a free account, limited to 10 App IDs
    /// every 7 days. Assumed until the teams are refreshed.
    pub is_free: bool,
}

impl From<&GsaTeam> for TeamInfo {
    fn from(team: &GsaTeam) -> Self {
        TeamInfo {
            id: team.team_id.clone(),
            name: team.name.clone(),
            is_free: team.is_free.unwrap_or(true),
        }
    }
}

/// Returns the saved accounts, sorted by email address.
#[uniffi::export]
pub fn accounts() -> Result<Vec<AccountInfo>> {
    let store = load_store()?;
    let selected = store.selected_account().map(|a| a.email().clone());

    let mut accounts: Vec<_> = store
        .accounts()
        .values()
        .map(|a| AccountInfo::new(a, selected.as_ref() == Some(a.email())))
        .collect();
    accounts.sort_by(|a, b| a.email.cmp(&b.email));
    Ok(accounts)
}

/// Signs apps with this team of the account.
#[uniffi::export]
pub fn select_team(email: String, team_id: String) -> Result<()> {
    update_store(|store| {
        store
            .update_account_team_sync(&email, team_id)
            .and_then(|()| store.account_select_sync(&email))
            .map_err(|_| SideroadError::AccountNotFound)
    })
}

/// Removes the account from this Mac. If it was used to sign apps, the
/// first other account is used instead.
#[uniffi::export]
pub fn remove_account(email: String) -> Result<()> {
    update_store(|store| {
        store.accounts_remove_sync(&email)?;
        if store.selected_account().is_none() {
            if let Some(other) = store.accounts().keys().min().cloned() {
                store.account_select_sync(&other)?;
            }
        }
        Ok(())
    })
}

/// Asks Apple for the teams of the account, and saves them.
#[uniffi::export]
pub async fn refresh_teams(email: String) -> Result<Vec<TeamInfo>> {
    let account = gsa_account(&email)?;
    let teams = runtime::spawn(async move {
        let session = open_session(&account).await?;
        let teams = session.qh_list_teams().await?.teams;
        Ok::<_, SideroadError>(teams.iter().map(GsaTeam::from).collect::<Vec<_>>())
    })
    .await?;

    update_store(|store| {
        store
            .update_account_teams_sync(&email, teams.clone())
            .map_err(|_| SideroadError::AccountNotFound)
    })?;
    Ok(teams.iter().map(TeamInfo::from).collect())
}

/// An App ID registered by a team.
#[derive(Debug, Clone, uniffi::Record)]
pub struct AppIdInfo {
    /// Identifier of the App ID for Apple, to delete it.
    pub id: String,
    pub name: String,
    /// Bundle identifier of the app.
    pub identifier: String,
    /// When Apple removes the App ID, for free accounts.
    pub expiration_date: Option<std::time::SystemTime>,
}

/// Returns the App IDs registered by the team, the next to expire first,
/// then by name.
#[uniffi::export]
pub async fn app_ids(email: String, team_id: String) -> Result<Vec<AppIdInfo>> {
    let account = gsa_account(&email)?;
    runtime::spawn(async move {
        let session = open_session(&account).await?;
        let mut app_ids: Vec<_> = session
            .qh_list_app_ids(&team_id)
            .await?
            .app_ids
            .into_iter()
            .map(|a| AppIdInfo {
                id: a.app_id_id,
                name: a.name,
                identifier: a.identifier,
                expiration_date: a.expiration_date.map(Into::into),
            })
            .collect();
        // The next to expire first: it frees up a place for free accounts.
        app_ids.sort_by(|a, b| match (a.expiration_date, b.expiration_date) {
            (Some(a_date), Some(b_date)) if a_date != b_date => a_date.cmp(&b_date),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            _ => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
        });
        Ok(app_ids)
    })
    .await
}

/// A device registered by a team, on which its apps can be installed.
#[derive(Debug, Clone, uniffi::Record)]
pub struct RegisteredDevice {
    pub name: String,
    pub udid: String,
    pub kind: DeviceKind,
    /// When Apple removes the device, if it gives a date.
    pub expiration_date: Option<std::time::SystemTime>,
}

/// Returns the devices registered by the team, by name.
#[uniffi::export]
pub async fn registered_devices(email: String, team_id: String) -> Result<Vec<RegisteredDevice>> {
    let account = gsa_account(&email)?;
    runtime::spawn(async move {
        let session = open_session(&account).await?;
        let mut devices: Vec<_> = session
            .qh_list_devices(&team_id)
            .await?
            .devices
            .into_iter()
            .map(|d| {
                let kind = DeviceKind::from_registered_class(&d.device_class);
                if kind == DeviceKind::Unknown {
                    log::warn!("Unknown device class: {}", d.device_class);
                }
                RegisteredDevice {
                    name: d.name,
                    udid: d.device_number,
                    kind,
                    expiration_date: d.expiration_date.map(Into::into),
                }
            })
            .collect();
        devices.sort_by_key(|d| d.name.to_lowercase());
        Ok(devices)
    })
    .await
}

/// The App ID limit error, with the team and when its next App ID expires.
pub(crate) async fn app_id_limit_reached(
    account: &GsaAccount,
    session: &DeveloperSession,
    team_id: &String,
) -> SideroadError {
    let team_name = account
        .teams()
        .iter()
        .find(|t| &t.team_id == team_id)
        .map(|t| t.name.clone());
    let next_expiration = match session.qh_list_app_ids(team_id).await {
        Ok(response) => response
            .app_ids
            .into_iter()
            .filter_map(|a| a.expiration_date.map(std::time::SystemTime::from))
            .min(),
        Err(e) => {
            log::warn!("Cannot list the App IDs: {e}");
            None
        }
    };
    SideroadError::AppIdLimitReached {
        team_id: team_id.clone(),
        team_name,
        next_expiration,
    }
}

/// Deletes an App ID of the team.
#[uniffi::export]
pub async fn delete_app_id(email: String, team_id: String, app_id: String) -> Result<()> {
    let account = gsa_account(&email)?;
    runtime::spawn(async move {
        let session = open_session(&account).await?;
        session.qh_delete_app_id(&team_id, &app_id).await?;
        Ok(())
    })
    .await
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
        let info = AccountInfo::new(&gsa, true);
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

/// Gets the signing certificate of the account in the team, creating it if
/// needed, and returns it as a PKCS#12 file without password (for SideStore,
/// Feather…).
#[uniffi::export]
pub async fn export_certificate(
    email: String,
    team_id: String,
    confirmation: Arc<dyn CertificateResetConfirmation>,
) -> Result<Vec<u8>> {
    let account = gsa_account(&email)?;
    runtime::spawn_blocking(move || async move {
        let session = open_session(&account).await?;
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

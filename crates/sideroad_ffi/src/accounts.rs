use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use sideroad_core::auth::anisette_data::AnisetteData;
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

pub(crate) fn gsa_account(account_id: &str) -> Result<GsaAccount> {
    load_store()?
        .get_account(account_id)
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

/// Anisette data shared by all the sessions: it belongs to the machine, not to
/// an account, and setting it up takes several requests to the server.
static ANISETTE: Mutex<Option<Arc<tokio::sync::Mutex<AnisetteData>>>> = Mutex::new(None);
/// Sets up the shared anisette data once when several calls need it at once.
static ANISETTE_SETUP: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

async fn shared_anisette() -> Result<Arc<tokio::sync::Mutex<AnisetteData>>> {
    if let Some(anisette) = ANISETTE.lock().unwrap().clone() {
        return Ok(anisette);
    }
    let _setup = ANISETTE_SETUP.lock().await;
    if let Some(anisette) = ANISETTE.lock().unwrap().clone() {
        return Ok(anisette);
    }
    let anisette = Arc::new(tokio::sync::Mutex::new(
        AnisetteData::new(anisette_configuration()).await?,
    ));
    *ANISETTE.lock().unwrap() = Some(anisette.clone());
    Ok(anisette)
}

/// Sets up the anisette data again at its next use.
fn forget_anisette() {
    *ANISETTE.lock().unwrap() = None;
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
            return Err(SideroadError::InvalidAnisetteServer);
        }
    }
    let _guard = STORE_LOCK.lock().unwrap();
    load_settings()?.set_anisette_server_sync(server)?;
    forget_anisette();
    Ok(())
}

/// Opens a developer session, which lists the teams to test it.
async fn open_session(account: &GsaAccount) -> Result<DeveloperSession> {
    DeveloperSession::new_with_anisette(
        account.adsid().clone(),
        account.xcode_gs_token().clone(),
        shared_anisette().await?,
    )
    .await
    .map_err(|e| SideroadError::from(e).for_account(account))
}

/// Opens a developer session and returns it with the team to use: the
/// chosen one, or else the first team of the account.
pub(crate) async fn developer_session(account: &GsaAccount) -> Result<(DeveloperSession, String)> {
    // Listing the teams tests the session too.
    let session = DeveloperSession::new_unchecked(
        account.adsid().clone(),
        account.xcode_gs_token().clone(),
        shared_anisette().await?,
    )?;

    let teams = session
        .qh_list_teams()
        .await
        .map_err(|e| SideroadError::from(e).for_account(account))?
        .teams;

    // Keep the saved teams up to date for the team menu.
    let saved: Vec<GsaTeam> = teams.iter().map(GsaTeam::from).collect();
    if saved != account.teams() {
        let id = account.adsid();
        if let Err(e) = update_store(|store| Ok(store.update_account_teams_sync(id, saved)?)) {
            log::warn!("Cannot save the teams of {}: {e}", account.email());
        }
    }

    let Some(first_team) = teams.first() else {
        return Err(SideroadError::NoTeam);
    };

    let team_id = account.selected_team_id();
    if team_id.is_empty() {
        return Ok((session, first_team.team_id.clone()));
    }
    if !teams.iter().any(|t| &t.team_id == team_id) {
        return Err(SideroadError::TeamUnavailable {
            team_id: team_id.clone(),
        });
    }
    Ok((session, team_id.clone()))
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct AccountInfo {
    /// Identifier of the account for Apple (`adsid`), which never changes.
    pub id: String,
    /// Canonical name of the account, usually its primary email address.
    pub email: String,
    pub first_name: String,
    /// Team used for signing; empty until one is chosen.
    pub selected_team_id: String,
    /// Teams of the account, as saved at sign-in or at the last refresh.
    pub teams: Vec<TeamInfo>,
    /// Whether this account is used to sign apps.
    pub is_selected: bool,
}

impl AccountInfo {
    fn new(account: &GsaAccount, is_selected: bool) -> Self {
        AccountInfo {
            id: account.adsid().clone(),
            email: account.email().clone(),
            first_name: account.first_name().clone(),
            selected_team_id: account.selected_team_id().clone(),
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
    let selected = store.selected_account().map(|a| a.adsid().clone());

    let mut accounts: Vec<_> = store
        .accounts()
        .values()
        .map(|a| AccountInfo::new(a, selected.as_ref() == Some(a.adsid())))
        .collect();
    accounts.sort_by(|a, b| a.email.cmp(&b.email));
    Ok(accounts)
}

/// Signs apps with this team of the account.
#[uniffi::export]
pub fn select_team(account_id: String, team_id: String) -> Result<()> {
    update_store(|store| {
        store
            .update_account_team_sync(&account_id, team_id)
            .and_then(|()| store.account_select_sync(&account_id))
            .map_err(|_| SideroadError::AccountNotFound)
    })
}

/// Removes the account from this Mac. If it was used to sign apps, the
/// first other account by name is used instead.
#[uniffi::export]
pub fn remove_account(account_id: String) -> Result<()> {
    update_store(|store| {
        store.accounts_remove_sync(&account_id)?;
        if store.selected_account().is_none() {
            let other = store
                .accounts()
                .values()
                .min_by(|a, b| a.email().cmp(b.email()))
                .map(|a| a.adsid().clone());
            if let Some(other) = other {
                store.account_select_sync(&other)?;
            }
        }
        Ok(())
    })
}

/// Asks Apple for the teams of the account, and saves them.
#[uniffi::export]
pub async fn refresh_teams(account_id: String) -> Result<Vec<TeamInfo>> {
    let account = gsa_account(&account_id)?;
    let teams = runtime::spawn(async move {
        let session = open_session(&account).await?;
        let teams = session.qh_list_teams().await?.teams;
        Ok::<_, SideroadError>(teams.iter().map(GsaTeam::from).collect::<Vec<_>>())
    })
    .await?;

    update_store(|store| {
        store
            .update_account_teams_sync(&account_id, teams.clone())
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
pub async fn app_ids(account_id: String, team_id: String) -> Result<Vec<AppIdInfo>> {
    let account = gsa_account(&account_id)?;
    runtime::spawn(async move {
        let session = open_session(&account).await?;
        // Only QH gives the expiration dates.
        let (app_ids, qh_app_ids) = futures::join!(
            session.v1_list_app_ids(&team_id, None),
            session.qh_list_app_ids(&team_id)
        );
        let expiration_dates: HashMap<String, std::time::SystemTime> = match qh_app_ids {
            Ok(response) => response
                .app_ids
                .into_iter()
                .filter_map(|a| Some((a.identifier, a.expiration_date?.into())))
                .collect(),
            Err(e) => {
                log::warn!("Cannot get the expiration dates of the App IDs: {e}");
                HashMap::new()
            }
        };
        let mut app_ids: Vec<_> = app_ids?
            .data
            .into_iter()
            .map(|a| AppIdInfo {
                expiration_date: expiration_dates.get(&a.attributes.identifier).copied(),
                id: a.id,
                name: a.attributes.name,
                identifier: a.attributes.identifier,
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
pub async fn registered_devices(
    account_id: String,
    team_id: String,
) -> Result<Vec<RegisteredDevice>> {
    let account = gsa_account(&account_id)?;
    runtime::spawn(async move {
        let session = open_session(&account).await?;
        // Only QH gives the expiration dates.
        let (devices, qh_devices) = futures::join!(
            session.v1_list_devices(&team_id),
            session.qh_list_devices(&team_id)
        );
        let expiration_dates: HashMap<String, std::time::SystemTime> = match qh_devices {
            Ok(response) => response
                .devices
                .into_iter()
                .filter_map(|d| Some((d.device_number.to_lowercase(), d.expiration_date?.into())))
                .collect(),
            Err(e) => {
                log::warn!("Cannot get the expiration dates of the devices: {e}");
                HashMap::new()
            }
        };
        let mut devices: Vec<_> = devices?
            .into_iter()
            .map(|d| {
                let class = d.attributes.device_class.unwrap_or_default();
                let kind = DeviceKind::from_registered_class(&class);
                if kind == DeviceKind::Unknown {
                    log::warn!("Unknown device class: {class}");
                }
                RegisteredDevice {
                    expiration_date: expiration_dates
                        .get(&d.attributes.udid.to_lowercase())
                        .copied(),
                    name: d.attributes.name,
                    udid: d.attributes.udid,
                    kind,
                }
            })
            .collect();
        devices.sort_by_key(|d| d.name.to_lowercase());
        Ok(devices)
    })
    .await
}

/// Gets the signing certificate of the account in the team, creating it if
/// needed under the name "<name of the Mac> (Sideroad)".
pub(crate) async fn signing_identity(
    account: &GsaAccount,
    session: &DeveloperSession,
    team_id: &String,
    is_export: bool,
) -> Result<CertificateIdentity> {
    let result = CertificateIdentity::new_with_session(
        session,
        get_data_path(),
        Some(certificate_machine_name()),
        team_id,
        is_export,
    )
    .await;
    match result {
        Ok(identity) => Ok(identity),
        Err(sideroad_core::Error::CertificateLimitReached) => {
            Err(SideroadError::CertificateLimitReached {
                team_id: team_id.clone(),
                team_name: team_name(account, team_id),
            })
        }
        Err(error) => Err(error.into()),
    }
}

/// Machine name of the certificates Sideroad creates, such as
/// "MacBook Pro (Sideroad)".
fn certificate_machine_name() -> String {
    let name = std::process::Command::new("/usr/sbin/scutil")
        .args(["--get", "ComputerName"])
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_owned())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "Mac".to_owned());
    format!("{name} (Sideroad)")
}

fn team_name(account: &GsaAccount, team_id: &String) -> Option<String> {
    account
        .teams()
        .iter()
        .find(|t| &t.team_id == team_id)
        .map(|t| t.name.clone())
}

/// A development certificate of a team.
#[derive(Debug, Clone, uniffi::Record)]
pub struct CertificateInfo {
    /// Identifier of the certificate for Apple, to revoke it.
    pub id: String,
    /// Such as "Apple Development: John Appleseed".
    pub name: String,
    /// Name given by the tool that created the certificate, such as
    /// "MacBook Pro (Sideroad)", "AltStore" or "Xcode".
    pub machine_name: Option<String>,
    pub expiration_date: Option<std::time::SystemTime>,
    /// Whether Sideroad signs apps with it on this Mac: its private key is
    /// stored here.
    pub is_used_by_this_mac: bool,
}

/// Returns the development certificates of the team, the next to expire
/// first.
#[uniffi::export]
pub async fn certificates(account_id: String, team_id: String) -> Result<Vec<CertificateInfo>> {
    let account = gsa_account(&account_id)?;
    runtime::spawn(async move {
        let session = open_session(&account).await?;
        let certificates = session.v1_list_certs(&team_id).await?;
        let local_id =
            CertificateIdentity::local_certificate_id(get_data_path(), &team_id, &certificates);
        let mut certificates: Vec<_> = certificates
            .into_iter()
            .map(|c| CertificateInfo {
                is_used_by_this_mac: local_id.as_ref() == Some(&c.id),
                expiration_date: c.expiration_date(),
                id: c.id,
                name: c.attributes.name,
                machine_name: c.attributes.machine_name,
            })
            .collect();
        certificates.sort_by(|a, b| a.expiration_date.cmp(&b.expiration_date));
        Ok(certificates)
    })
    .await
}

/// Revokes a development certificate of the team.
#[uniffi::export]
pub async fn revoke_certificate(account_id: String, team_id: String, id: String) -> Result<()> {
    let account = gsa_account(&account_id)?;
    runtime::spawn(async move {
        let session = open_session(&account).await?;
        session.v1_revoke_cert(&team_id, &id).await?;
        Ok(())
    })
    .await
}

/// The App ID limit error, with the team and when its next App ID expires.
pub(crate) async fn app_id_limit_reached(
    account: &GsaAccount,
    session: &DeveloperSession,
    team_id: &String,
) -> SideroadError {
    let team_name = team_name(account, team_id);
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
pub async fn delete_app_id(account_id: String, team_id: String, app_id: String) -> Result<()> {
    let account = gsa_account(&account_id)?;
    runtime::spawn(async move {
        let session = open_session(&account).await?;
        session.v1_delete_app_id(&team_id, &app_id).await?;
        Ok(())
    })
    .await
}

/// Deletes the anisette data, so that a new identity is provisioned at the
/// next sign-in.
#[uniffi::export]
pub fn reset_anisette_data() -> Result<()> {
    let path = get_data_path().join("state.plist");
    let result = match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
    };
    forget_anisette();
    result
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

        let anisette = shared_anisette().await?.lock().await.clone();
        let result = Account::login_with_anisette(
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
            anisette,
        )
        .await;

        let account = match result {
            Ok(account) => account,
            Err(_) if cancelled.load(Ordering::Relaxed) => return Err(SideroadError::Cancelled),
            Err(e) => return Err(e.into()),
        };

        let gsa = sideroad_store::account_from_session(account).await?;
        let info = AccountInfo::new(&gsa, true);
        update_store(|store| Ok(store.accounts_add_sync(gsa)?))?;
        Ok(info)
    })
    .await
}

/// Gets the signing certificate of the account in the team, creating it if
/// needed, and returns it as a PKCS#12 file without password (for SideStore,
/// Feather…).
#[uniffi::export]
pub async fn export_certificate(account_id: String, team_id: String) -> Result<Vec<u8>> {
    let account = gsa_account(&account_id)?;
    runtime::spawn_blocking(move || async move {
        let session = open_session(&account).await?;
        let identity = signing_identity(&account, &session, &team_id, true).await?;

        identity
            .p12_data
            .ok_or(SideroadError::CertificateExportFailed)
    })
    .await
}

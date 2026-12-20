use std::collections::HashMap;
use std::sync::Arc;

use sideroad_auth::grandslam::{self, Challenge, CodeMethod};
use sideroad_auth::{Anisette, GrandSlam, Locale, SignIn};
use sideroad_core::CertificateIdentity;
use sideroad_core::developer::DeveloperSession;
use sideroad_core::developer::qh::teams::Team;

use crate::devices::DeviceKind;
use crate::error::{Result, SideroadError};
use crate::runtime;

/// What Apple needs to act on behalf of an account: its identifier and the
/// token GrandSlam gave at sign-in.
#[derive(Clone, uniffi::Record)]
pub struct AccountCredentials {
    /// Identifier of the account for Apple, which never changes.
    pub adsid: String,
    /// Token from GrandSlam (`gsa.apple.com`), sent in the
    /// `X-Apple-GS-Token` header.
    pub gs_token: String,
}

/// Keeps the private keys of the signing certificates, one per account and
/// team. Called from background threads.
#[uniffi::export(with_foreign)]
pub trait SigningKeyStore: Send + Sync {
    /// Private key (PKCS#8 PEM) of the certificate of the account in the
    /// team, if one was saved.
    fn signing_key(&self, adsid: String, team_id: String) -> Option<String>;
    /// Saves the private key of a certificate just created.
    fn save_signing_key(&self, adsid: String, team_id: String, key: String);
}

/// Identity of this Mac for Apple, created by the Anisette server: Apple
/// binds the sessions to it.
#[derive(Clone, uniffi::Record)]
pub struct AnisetteIdentity {
    /// Random identifier of the Mac, as a UUID.
    pub device_id: String,
    /// What ADI keeps after provisioning (`adi.pb`).
    pub provisioning_data: Vec<u8>,
}

/// Keeps the Anisette identity of this Mac. Called from background threads,
/// the first time Anisette data is needed.
#[uniffi::export(with_foreign)]
pub trait AnisetteIdentityStore: Send + Sync {
    fn anisette_identity(&self) -> Option<AnisetteIdentity>;
    /// Saves the identity created by a provisioning.
    fn save_anisette_identity(&self, identity: AnisetteIdentity);
}

/// Adapts the store of the app to `sideroad_auth`.
struct IdentityStore(Arc<dyn AnisetteIdentityStore>);

impl sideroad_auth::IdentityStore for IdentityStore {
    fn identity(&self) -> Option<sideroad_auth::Identity> {
        let identity = self.0.anisette_identity()?;
        let device_id = uuid::Uuid::parse_str(&identity.device_id).ok()?;
        Some(sideroad_auth::Identity {
            device_id: device_id.into_bytes(),
            provisioning_data: identity.provisioning_data,
        })
    }

    fn save_identity(&self, identity: &sideroad_auth::Identity) {
        self.0.save_anisette_identity(AnisetteIdentity {
            device_id: uuid::Uuid::from_bytes(identity.device_id)
                .hyphenated()
                .to_string()
                .to_uppercase(),
            provisioning_data: identity.provisioning_data.clone(),
        });
    }
}

/// Address of the anisette server used when none is chosen.
#[uniffi::export]
pub fn default_anisette_server() -> String {
    sideroad_auth::anisette::DEFAULT_SERVER.to_owned()
}

/// Talks to Apple for the app. It keeps nothing but the anisette data in
/// memory: the app passes the account, the team and the options of each
/// call.
#[derive(uniffi::Object)]
pub struct Backend {
    /// Shared by all the calls: it belongs to the machine, not to an
    /// account.
    anisette: Arc<Anisette>,
    grandslam: GrandSlam,
}

impl Backend {
    /// Opens a developer session, which lists the teams to test it.
    async fn open_session(
        &self,
        account: &AccountCredentials,
    ) -> Result<DeveloperSession> {
        DeveloperSession::new_with_anisette(
            account.adsid.clone(),
            account.gs_token.clone(),
            self.anisette.clone(),
        )
        .await
        .map_err(SideroadError::from)
    }

    /// Opens a developer session and checks that the account is still a
    /// member of the team. Returns the session and the name of the team.
    pub(crate) async fn developer_session(
        &self,
        account: &AccountCredentials,
        team_id: &str,
    ) -> Result<(DeveloperSession, String)> {
        let session = DeveloperSession::new_unchecked(
            account.adsid.clone(),
            account.gs_token.clone(),
            self.anisette.clone(),
        )?;
        // Listing the teams tests the session too.
        let teams = session.qh_list_teams().await?.teams;
        match teams.into_iter().find(|team| team.team_id == team_id) {
            Some(team) => Ok((session, team.name)),
            None if team_id.is_empty() => Err(SideroadError::NoTeam),
            None => Err(SideroadError::TeamUnavailable {
                team_id: team_id.to_owned(),
            }),
        }
    }
}

/// Gets the signing certificate of the account in the team, creating it if
/// needed under the name "<name of the Mac> (Sideroad)".
pub(crate) async fn signing_identity(
    session: &DeveloperSession,
    account: &AccountCredentials,
    team_id: &str,
    team_name: Option<String>,
    keys: &dyn SigningKeyStore,
    is_export: bool,
) -> Result<CertificateIdentity> {
    let team_id = team_id.to_owned();
    let key = keys.signing_key(account.adsid.clone(), team_id.clone());
    let result = CertificateIdentity::new_with_key(
        session,
        key.as_deref(),
        Some(certificate_machine_name()),
        &team_id,
        is_export,
    )
    .await;
    match result {
        Ok((identity, new_key)) => {
            if let Some(new_key) = new_key {
                keys.save_signing_key(account.adsid.clone(), team_id, new_key);
            }
            Ok(identity)
        }
        Err(sideroad_core::Error::CertificateLimitReached) => {
            Err(SideroadError::CertificateLimitReached { team_id, team_name })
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

/// The App ID limit error, with the team and when its next App ID expires.
pub(crate) async fn app_id_limit_reached(
    session: &DeveloperSession,
    team_id: &str,
    team_name: Option<String>,
) -> SideroadError {
    let team_id = team_id.to_owned();
    let next_expiration = match session.qh_list_app_ids(&team_id).await {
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
        team_id,
        team_name,
        next_expiration,
    }
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct TeamInfo {
    pub id: String,
    pub name: String,
    /// Whether it is the free team of a free account, limited to 10 App IDs
    /// every 7 days.
    pub is_free: bool,
}

impl From<&Team> for TeamInfo {
    fn from(team: &Team) -> Self {
        TeamInfo {
            id: team.team_id.clone(),
            name: team.name.clone(),
            is_free: team.is_free(),
        }
    }
}

/// An account just signed in, for the app to save.
#[derive(Clone, uniffi::Record)]
pub struct SignedInAccount {
    pub credentials: AccountCredentials,
    /// Canonical name of the account (`acname`), usually its primary email
    /// address, whatever was typed to sign in.
    pub name: String,
    pub first_name: String,
    /// Teams of the account, in Apple's order.
    pub teams: Vec<TeamInfo>,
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

/// A device registered by a team, on which its apps can be installed.
#[derive(Debug, Clone, uniffi::Record)]
pub struct RegisteredDevice {
    pub name: String,
    pub udid: String,
    pub kind: DeviceKind,
    /// When Apple removes the device, if it gives a date.
    pub expiration_date: Option<std::time::SystemTime>,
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
    /// Whether Sideroad signs apps with it on this Mac: the app keeps its
    /// private key.
    pub is_used_by_this_mac: bool,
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
    /// Whether the previous code was incorrect.
    pub incorrect_code: bool,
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

#[uniffi::export]
impl Backend {
    /// Uses this anisette server, or the default one when `None` or empty.
    /// `locale`, such as `fr_FR`, is the language of Apple's messages.
    #[uniffi::constructor]
    pub fn new(
        anisette_server: Option<String>,
        locale: String,
        identities: Arc<dyn AnisetteIdentityStore>,
    ) -> Result<Arc<Self>> {
        let anisette_server =
            anisette_server.filter(|server| !server.trim().is_empty());
        let http =
            sideroad_auth::http_client().map_err(SideroadError::failed)?;
        let anisette = Anisette::new(
            http.clone(),
            anisette_server.as_deref(),
            Arc::new(IdentityStore(identities)),
        )
        .map_err(|_| SideroadError::InvalidAnisetteServer)?;
        let anisette = Arc::new(anisette);
        // Until the developer API is rewritten, it reads the locale here.
        sideroad_core::set_locale(&locale);
        let locale = Locale::new(&locale).unwrap_or_default();
        let grandslam = GrandSlam::new(http, anisette.clone(), locale);
        Ok(Arc::new(Backend {
            anisette,
            grandslam,
        }))
    }

    /// Signs in to an Apple Account, asking `prompt` for the two-factor code
    /// if needed.
    pub async fn sign_in(
        self: Arc<Self>,
        email: String,
        password: String,
        prompt: Arc<dyn TwoFactorPrompt>,
    ) -> Result<SignedInAccount> {
        runtime::spawn(async move {
            let mut step = self.grandslam.sign_in(&email, &password).await?;
            let account = loop {
                match step {
                    SignIn::Done(account) => break account,
                    SignIn::NeedsCode(challenge) => {
                        step = ask_code(challenge, prompt.as_ref()).await?;
                    }
                }
            };
            let name = account.name.clone().ok_or_else(|| {
                SideroadError::failed(
                    "Apple didn't give the name of the account.",
                )
            })?;
            let gs_token = account.gs_token().await?;
            let session = DeveloperSession::new_unchecked(
                account.adsid.0.clone(),
                gs_token.0.clone(),
                self.anisette.clone(),
            )?;
            let teams = session.qh_list_teams().await?.teams;
            Ok(SignedInAccount {
                credentials: AccountCredentials {
                    adsid: account.adsid.0,
                    gs_token: gs_token.0,
                },
                name,
                first_name: account.first_name,
                teams: teams.iter().map(TeamInfo::from).collect(),
            })
        })
        .await
    }

    /// Asks Apple for the teams of the account, in Apple's order.
    pub async fn teams(
        self: Arc<Self>,
        account: AccountCredentials,
    ) -> Result<Vec<TeamInfo>> {
        runtime::spawn(async move {
            let session = self.open_session(&account).await?;
            let teams = session.qh_list_teams().await?.teams;
            Ok(teams.iter().map(TeamInfo::from).collect())
        })
        .await
    }

    /// Returns the App IDs registered by the team, the next to expire first,
    /// then by name.
    pub async fn app_ids(
        self: Arc<Self>,
        account: AccountCredentials,
        team_id: String,
    ) -> Result<Vec<AppIdInfo>> {
        runtime::spawn(async move {
            let session = self.open_session(&account).await?;
            // Only QH gives the expiration dates.
            let (app_ids, qh_app_ids) = futures::join!(
                session.v1_list_app_ids(&team_id, None),
                session.qh_list_app_ids(&team_id)
            );
            let expiration_dates: HashMap<String, std::time::SystemTime> =
                match qh_app_ids {
                    Ok(response) => response
                        .app_ids
                        .into_iter()
                        .filter_map(|a| {
                            Some((a.identifier, a.expiration_date?.into()))
                        })
                        .collect(),
                    Err(e) => {
                        log::warn!(
                            "Cannot get the expiration dates of the App IDs: {e}"
                        );
                        HashMap::new()
                    }
                };
            let mut app_ids: Vec<_> = app_ids?
                .data
                .into_iter()
                .map(|a| AppIdInfo {
                    expiration_date: expiration_dates
                        .get(&a.attributes.identifier)
                        .copied(),
                    id: a.id,
                    name: a.attributes.name,
                    identifier: a.attributes.identifier,
                })
                .collect();
            // The next to expire first: it frees up a place for free accounts.
            app_ids.sort_by(|a, b| {
                match (a.expiration_date, b.expiration_date) {
                    (Some(a_date), Some(b_date)) if a_date != b_date => {
                        a_date.cmp(&b_date)
                    }
                    (Some(_), None) => std::cmp::Ordering::Less,
                    (None, Some(_)) => std::cmp::Ordering::Greater,
                    _ => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
                }
            });
            Ok(app_ids)
        })
        .await
    }

    /// Deletes an App ID of the team.
    pub async fn delete_app_id(
        self: Arc<Self>,
        account: AccountCredentials,
        team_id: String,
        app_id: String,
    ) -> Result<()> {
        runtime::spawn(async move {
            let session = self.open_session(&account).await?;
            session.v1_delete_app_id(&team_id, &app_id).await?;
            Ok(())
        })
        .await
    }

    /// Returns the devices registered by the team, by name.
    pub async fn registered_devices(
        self: Arc<Self>,
        account: AccountCredentials,
        team_id: String,
    ) -> Result<Vec<RegisteredDevice>> {
        runtime::spawn(async move {
            let session = self.open_session(&account).await?;
            // Only QH gives the expiration dates.
            let (devices, qh_devices) = futures::join!(
                session.v1_list_devices(&team_id),
                session.qh_list_devices(&team_id)
            );
            let expiration_dates: HashMap<String, std::time::SystemTime> =
                match qh_devices {
                    Ok(response) => response
                        .devices
                        .into_iter()
                        .filter_map(|d| {
                            Some((
                                d.device_number.to_lowercase(),
                                d.expiration_date?.into(),
                            ))
                        })
                        .collect(),
                    Err(e) => {
                        log::warn!(
                            "Cannot get the expiration dates of the devices: {e}"
                        );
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

    /// Returns the development certificates of the team, the next to expire
    /// first.
    pub async fn certificates(
        self: Arc<Self>,
        account: AccountCredentials,
        team_id: String,
        keys: Arc<dyn SigningKeyStore>,
    ) -> Result<Vec<CertificateInfo>> {
        runtime::spawn(async move {
            let session = self.open_session(&account).await?;
            let certificates = session.v1_list_certs(&team_id).await?;
            let local_id = keys
                .signing_key(account.adsid.clone(), team_id.clone())
                .and_then(|key| {
                    CertificateIdentity::certificate_id_with_key(
                        &key,
                        &certificates,
                    )
                });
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
            certificates
                .sort_by(|a, b| a.expiration_date.cmp(&b.expiration_date));
            Ok(certificates)
        })
        .await
    }

    /// Revokes a development certificate of the team.
    pub async fn revoke_certificate(
        self: Arc<Self>,
        account: AccountCredentials,
        team_id: String,
        id: String,
    ) -> Result<()> {
        runtime::spawn(async move {
            let session = self.open_session(&account).await?;
            session.v1_revoke_cert(&team_id, &id).await?;
            Ok(())
        })
        .await
    }

    /// Gets the signing certificate of the account in the team, creating it
    /// if needed, and returns it as a PKCS#12 file without password (for
    /// SideStore, Feather…).
    pub async fn export_certificate(
        self: Arc<Self>,
        account: AccountCredentials,
        team_id: String,
        keys: Arc<dyn SigningKeyStore>,
    ) -> Result<Vec<u8>> {
        runtime::spawn_blocking(move || async move {
            let (session, team_name) =
                self.developer_session(&account, &team_id).await?;
            let identity = signing_identity(
                &session,
                &account,
                &team_id,
                Some(team_name),
                keys.as_ref(),
                true,
            )
            .await?;
            identity
                .p12_data
                .ok_or(SideroadError::CertificateExportFailed)
        })
        .await
    }
}

/// Asks the user for the code until it's correct, sending it by SMS on
/// request. Returns the next step of the sign-in.
async fn ask_code(
    mut challenge: Challenge,
    prompt: &dyn TwoFactorPrompt,
) -> Result<SignIn> {
    let mut incorrect_code = false;
    loop {
        let info = TwoFactorPromptInfo {
            by_sms: matches!(challenge.method, CodeMethod::Sms { .. }),
            incorrect_code,
            phone_numbers: challenge
                .phone_numbers
                .iter()
                .map(|number| TrustedPhoneNumber {
                    id: number.id,
                    last_digits: number.last_digits.clone(),
                })
                .collect(),
        };
        match prompt.request_code(info).await {
            TwoFactorAnswer::Cancel => return Err(SideroadError::Cancelled),
            TwoFactorAnswer::SendSms { phone_number_id } => {
                challenge.send_sms(phone_number_id).await?;
                incorrect_code = false;
            }
            TwoFactorAnswer::Code { code } => {
                match challenge.submit(&code).await {
                    Err(grandslam::Error::Apple { code, .. })
                        if code == crate::error::INCORRECT_CODE =>
                    {
                        incorrect_code = true;
                    }
                    result => return Ok(result?),
                }
            }
        }
    }
}

use std::collections::HashMap;
use std::sync::Arc;
use std::time::SystemTime;

use sideroad_auth::anisette::IDENTITY_VERSION;
use sideroad_auth::grandslam::{self, Challenge, CodeMethod};
use sideroad_auth::{Adsid, Anisette, GrandSlam, GsToken, Locale, SignIn};
use sideroad_developer::app_ids::AppIdQuota;
use sideroad_developer::teams::Team;
use sideroad_developer::{AppIdId, CertificateId, Session, TeamId};
use sideroad_signing::{SigningIdentity, identity};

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
    /// Version of the provisioning that created it (see
    /// [`anisette_identity_version`]).
    pub version: u32,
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
        if identity.version != IDENTITY_VERSION {
            return None;
        }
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
            version: IDENTITY_VERSION,
        });
    }
}

/// Current version of the provisioning: an identity saved with another
/// version must be replaced, and the accounts must sign in again.
#[uniffi::export]
pub fn anisette_identity_version() -> u32 {
    IDENTITY_VERSION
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
    http: reqwest::Client,
    locale: Locale,
}

impl Backend {
    /// A developer session, not tested: its first request tells whether it
    /// is valid.
    fn session(&self, adsid: &str, gs_token: &str) -> Session {
        Session::new(
            self.http.clone(),
            self.anisette.clone(),
            self.locale.clone(),
            Adsid(adsid.to_owned()),
            GsToken(gs_token.to_owned()),
        )
    }

    /// A developer session of the account, not tested: its requests fail
    /// with `SessionExpired` if it has expired.
    fn account_session(&self, account: &AccountCredentials) -> Session {
        self.session(&account.adsid, &account.gs_token)
    }

    /// Opens a developer session and checks that the account is still a
    /// member of the team. Returns the session and the name of the team.
    pub(crate) async fn developer_session(
        &self,
        account: &AccountCredentials,
        team_id: &str,
    ) -> Result<(Session, String)> {
        let session = self.session(&account.adsid, &account.gs_token);
        // Listing the teams tests the session too.
        let teams = session.teams().await?;
        match teams.into_iter().find(|team| team.id.0 == team_id) {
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
    session: &Session,
    account: &AccountCredentials,
    team_id: &str,
    team_name: Option<String>,
    keys: &dyn SigningKeyStore,
) -> Result<SigningIdentity> {
    let team_id = team_id.to_owned();
    let key = keys.signing_key(account.adsid.clone(), team_id.clone());
    let result = identity::obtain(
        session,
        &TeamId(team_id.clone()),
        key.as_deref(),
        &certificate_machine_name(),
    )
    .await;
    match result {
        Ok((identity, new_key)) => {
            if let Some(new_key) = new_key {
                keys.save_signing_key(account.adsid.clone(), team_id, new_key);
            }
            Ok(identity)
        }
        Err(identity::Error::CertificateLimitReached) => {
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
    session: &Session,
    team_id: &str,
    team_name: Option<String>,
) -> SideroadError {
    let team = TeamId(team_id.to_owned());
    let next_expiration = match session.app_id_quota(&team).await {
        Ok(quota) => quota.expirations.into_values().min(),
        Err(e) => {
            log::warn!("Cannot list the App IDs: {e}");
            None
        }
    };
    SideroadError::AppIdLimitReached {
        team_id: team.0,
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
            id: team.id.0.clone(),
            name: team.name.clone(),
            is_free: team.is_free,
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
    pub expiration_date: Option<SystemTime>,
}

/// The App IDs registered by a team.
#[derive(Debug, Clone, uniffi::Record)]
pub struct AppIdList {
    /// The next to expire first, then by name.
    pub app_ids: Vec<AppIdInfo>,
    /// How many more App IDs a free team can create now, if Apple says:
    /// deleted ones still count for 7 days.
    pub available: Option<u32>,
}

/// A device registered by a team, on which its apps can be installed.
#[derive(Debug, Clone, uniffi::Record)]
pub struct RegisteredDevice {
    pub name: String,
    pub udid: String,
    pub kind: DeviceKind,
    /// When Apple removes the device, if it gives a date.
    pub expiration_date: Option<SystemTime>,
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
    pub expiration_date: Option<SystemTime>,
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
        let locale = Locale::new(&locale).unwrap_or_default();
        let grandslam =
            GrandSlam::new(http.clone(), anisette.clone(), locale.clone());
        Ok(Arc::new(Backend {
            anisette,
            grandslam,
            http,
            locale,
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
            let session = self.session(&account.adsid.0, &gs_token.0);
            let teams = session.teams().await?;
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
            let session = self.session(&account.adsid, &account.gs_token);
            let teams = session.teams().await?;
            Ok(teams.iter().map(TeamInfo::from).collect())
        })
        .await
    }

    /// Returns the App IDs registered by the team, and how many more it can
    /// create.
    pub async fn app_ids(
        self: Arc<Self>,
        account: AccountCredentials,
        team_id: String,
    ) -> Result<AppIdList> {
        runtime::spawn(async move {
            let session = self.account_session(&account);
            let team = TeamId(team_id);
            let (app_ids, quota) = futures::join!(
                session.app_ids(&team),
                session.app_id_quota(&team)
            );
            let quota = quota.unwrap_or_else(|e| {
                log::warn!("Cannot get the quota of the App IDs: {e}");
                AppIdQuota::default()
            });
            let expirations = quota.expirations;
            let mut app_ids: Vec<_> = app_ids?
                .into_iter()
                .map(|a| AppIdInfo {
                    expiration_date: expirations.get(&a.identifier).copied(),
                    id: a.id.0,
                    name: a.name,
                    identifier: a.identifier,
                })
                .collect();
            // The next to expire first.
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
            Ok(AppIdList {
                app_ids,
                available: quota.available,
            })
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
            let session = self.account_session(&account);
            let (team, app_id) = (TeamId(team_id), AppIdId(app_id));
            session.delete_app_id(&team, &app_id).await?;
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
            let session = self.account_session(&account);
            let team = TeamId(team_id);
            let (devices, expirations) = futures::join!(
                session.devices(&team),
                session.device_expirations(&team)
            );
            let expirations = expirations.unwrap_or_else(|e| {
                log::warn!(
                    "Cannot get the expiration dates of the devices: {e}"
                );
                HashMap::new()
            });
            let mut devices: Vec<_> = devices?
                .into_iter()
                .map(|d| {
                    let class = d.class.unwrap_or_default();
                    let kind = DeviceKind::from_registered_class(&class);
                    if kind == DeviceKind::Unknown {
                        log::warn!("Unknown device class: {class}");
                    }
                    RegisteredDevice {
                        expiration_date: expirations
                            .get(&d.udid.to_lowercase())
                            .copied(),
                        name: d.name,
                        udid: d.udid,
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
            let session = self.account_session(&account);
            let team = TeamId(team_id.clone());
            let certificates = session.certificates(&team).await?;
            let local_id = keys
                .signing_key(account.adsid.clone(), team_id.clone())
                .and_then(|key| {
                    identity::certificate_with_key(&key, &certificates)
                        .map(|certificate| certificate.id.clone())
                });
            let mut certificates: Vec<_> = certificates
                .into_iter()
                .map(|c| CertificateInfo {
                    is_used_by_this_mac: local_id.as_ref() == Some(&c.id),
                    expiration_date: c.expiration_date(),
                    id: c.id.0,
                    name: c.name,
                    machine_name: c.machine_name,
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
            let session = self.account_session(&account);
            let (team, id) = (TeamId(team_id), CertificateId(id));
            session.revoke_certificate(&team, &id).await?;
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
            )
            .await?;
            // Without password: the user doesn't know any.
            Ok(identity.pkcs12("")?)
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

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use sideroad_auth::IdentityStore as _;

    use super::*;

    #[derive(Default)]
    struct MemoryStore(Mutex<Option<AnisetteIdentity>>);

    impl AnisetteIdentityStore for MemoryStore {
        fn anisette_identity(&self) -> Option<AnisetteIdentity> {
            self.0.lock().unwrap().clone()
        }

        fn save_anisette_identity(&self, identity: AnisetteIdentity) {
            *self.0.lock().unwrap() = Some(identity);
        }
    }

    #[test]
    fn saves_the_identities_with_their_version() {
        let memory = Arc::new(MemoryStore::default());
        let store = IdentityStore(memory.clone());
        assert!(store.identity().is_none());

        store.save_identity(&sideroad_auth::Identity {
            device_id: [1; 16],
            provisioning_data: b"ADI".to_vec(),
        });
        let saved = memory.anisette_identity().unwrap();
        assert_eq!(saved.version, IDENTITY_VERSION);
        assert_eq!(saved.device_id, "01010101-0101-0101-0101-010101010101");
        let identity = store.identity().unwrap();
        assert_eq!(identity.device_id, [1; 16]);
        assert_eq!(identity.provisioning_data, b"ADI");
        assert_eq!(anisette_identity_version(), IDENTITY_VERSION);

        // Provisioned before a change that Apple requires.
        memory.save_anisette_identity(AnisetteIdentity {
            version: IDENTITY_VERSION - 1,
            ..saved.clone()
        });
        assert!(store.identity().is_none());

        // An invalid identifier.
        memory.save_anisette_identity(AnisetteIdentity {
            device_id: "none".to_owned(),
            ..saved
        });
        assert!(store.identity().is_none());
    }
}

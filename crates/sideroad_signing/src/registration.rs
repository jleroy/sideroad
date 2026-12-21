//! Registration of an app with a team: its App IDs, app groups and
//! capabilities, then a new development profile for each App ID.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use plist::{Dictionary, Value};
use sideroad_developer::app_ids::AppId;
use sideroad_developer::profiles::ProfileRequest;
use sideroad_developer::{
    AppGroupId, CertificateId, DeviceId, Session, TeamId,
};

use crate::profile::{self, Profile};
use crate::{Bundle, KnownApp, bundle, entitlements};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("The app couldn't be registered with the team")]
    Developer(#[from] sideroad_developer::Error),
    #[error("The app is invalid")]
    Bundle(#[from] bundle::Error),
    #[error("The entitlements of the app couldn't be read")]
    Entitlements(#[from] entitlements::Error),
    #[error("Apple's provisioning profile is invalid")]
    Profile(#[from] profile::Error),
    #[error("Apple didn't give the provisioning profile")]
    MissingProfile,
}

const APP_GROUPS_ENTITLEMENT: &str = "com.apple.security.application-groups";

/// Capabilities that free teams can't enable: Apple refuses the App ID.
const FREE_TEAM_FORBIDDEN_CAPABILITIES: &[&str] = &[
    "AUTOFILL_CREDENTIAL_PROVIDER",
    "APPLE_ID_AUTH",
    "NETWORK_SLICING",
    "MERCHANT_ACCESSIBILITY_CONTROL",
    "ICLOUD",
    "ICLOUD_EXTENDED_SHARE_ACCESS",
    "IN_APP_PURCHASE",
    "JOURNALING_SUGGESTIONS",
    "MDM_MANAGED_ASSOCIATED_DOMAINS",
];

/// What an app or app extension needs from the team.
#[derive(Clone, Debug, PartialEq)]
pub struct AppRegistration {
    /// Path of the bundle in the app, empty for the app itself.
    pub path: PathBuf,
    pub identifier: String,
    pub name: String,
    /// Identifiers of its app groups, with the team as suffix.
    pub app_groups: Vec<String>,
    /// Entitlements of its executable: the capabilities that grant them are
    /// enabled.
    pub entitlements: Dictionary,
}

/// What `app` needs from `team`: the app alone, or also its nested apps if
/// `extensions`. SideStore and AltStore are told their app groups.
pub fn plan(
    app: &Bundle,
    team: &str,
    extensions: bool,
    known: Option<KnownApp>,
) -> Result<Vec<AppRegistration>, Error> {
    let mut bundles = vec![app.clone()];
    if extensions {
        bundles.extend(app.nested_apps()?);
    }
    let mut registrations = Vec::new();
    for bundle in bundles {
        let identifier = bundle.identifier()?;
        let executable = entitlements::read(&bundle.executable()?)?;
        let entitlements = executable.unwrap_or_default();
        let groups: Option<Vec<&str>> = entitlements
            .get(APP_GROUPS_ENTITLEMENT)
            .and_then(Value::as_array)
            .map(|groups| groups.iter().filter_map(Value::as_string).collect());
        let mut app_groups = Vec::new();
        if let Some(groups) = &groups {
            // Only `group.` identifiers are app groups.
            let registered = groups
                .iter()
                .filter(|group| group.starts_with("group."))
                .map(|group| format!("{group}.{team}"));
            app_groups.extend(registered);
            if matches!(known, Some(KnownApp::SideStore | KnownApp::AltStore)) {
                let groups = app_groups.iter().cloned().map(Value::from);
                let groups = Value::Array(groups.collect());
                bundle.edit_info(|info| {
                    info.insert("ALTAppGroups".into(), groups);
                })?;
            }
            // A group of its own, which apps such as SideStore expect.
            let own = format!(
                "group.{}",
                bundle::identifier_for_team(&identifier, team)
            );
            if !app_groups.contains(&own) {
                app_groups.push(own);
            }
        }
        registrations.push(AppRegistration {
            path: bundle
                .path
                .strip_prefix(&app.path)
                .unwrap_or(&bundle.path)
                .to_owned(),
            name: bundle.name()?,
            identifier,
            app_groups,
            entitlements,
        });
    }
    Ok(registrations)
}

/// Registers `apps` with `team` and returns a new profile for each, by
/// path. The profiles include the certificate with `serial_number` (all
/// the development certificates if it isn't found) and every enabled iOS
/// device of the team.
pub async fn register(
    session: &Session,
    team: &TeamId,
    apps: &[AppRegistration],
    serial_number: Option<&str>,
) -> Result<BTreeMap<PathBuf, Profile>, Error> {
    let certificates = session.certificates(team).await?;
    let certificates: Vec<CertificateId> = match certificates
        .iter()
        .find(|c| Some(c.serial_number.as_str()) == serial_number)
    {
        Some(certificate) => vec![certificate.id.clone()],
        None => certificates.into_iter().map(|c| c.id).collect(),
    };
    let devices: Vec<DeviceId> = session
        .devices(team)
        .await?
        .into_iter()
        .filter(|device| device.enabled && device.platform == "IOS")
        .map(|device| device.id)
        .collect();
    let groups = app_groups(session, team, apps).await?;
    let capabilities = session.capabilities(team).await?;
    let app_ids = session.app_ids(team).await?;
    let profiles = session.profiles(team).await?;

    let mut result = BTreeMap::new();
    for app in apps {
        let app_id =
            match app_ids.iter().find(|a| a.identifier == app.identifier) {
                Some(app_id) => app_id.clone(),
                None => {
                    session
                        .create_app_id(team, &app.name, &app.identifier)
                        .await?
                }
            };
        let enabled: Vec<String> = capabilities
            .iter()
            .filter(|c| {
                !FREE_TEAM_FORBIDDEN_CAPABILITIES.contains(&c.id.as_str())
            })
            .filter(|c| {
                c.entitlements
                    .iter()
                    .any(|e| app.entitlements.contains_key(e))
            })
            .map(|c| c.id.clone())
            .collect();
        let app_groups: Vec<AppGroupId> = app
            .app_groups
            .iter()
            .filter_map(|identifier| groups.get(identifier).cloned())
            .collect();
        session
            .set_capabilities(team, &app_id, &enabled, &app_groups)
            .await?;
        let profile = renew_profile(
            session,
            team,
            &app_id,
            &profiles,
            &certificates,
            &devices,
        )
        .await?;
        result.insert(app.path.clone(), profile);
    }
    Ok(result)
}

/// The app groups of `apps`, created if needed, by identifier.
async fn app_groups(
    session: &Session,
    team: &TeamId,
    apps: &[AppRegistration],
) -> Result<BTreeMap<String, AppGroupId>, Error> {
    let needed: BTreeSet<&String> =
        apps.iter().flat_map(|app| &app.app_groups).collect();
    if needed.is_empty() {
        return Ok(BTreeMap::new());
    }
    let mut groups: BTreeMap<String, AppGroupId> = session
        .app_groups(team)
        .await?
        .into_iter()
        .map(|group| (group.identifier, group.id))
        .collect();
    for identifier in needed {
        if !groups.contains_key(identifier) {
            let group = session
                .create_app_group(team, identifier, identifier)
                .await?;
            groups.insert(group.identifier, group.id);
        }
    }
    Ok(groups)
}

/// Replaces the profile of the App ID, named "Sideroad <identifier>".
async fn renew_profile(
    session: &Session,
    team: &TeamId,
    app_id: &AppId,
    profiles: &[sideroad_developer::profiles::Profile],
    certificates: &[CertificateId],
    devices: &[DeviceId],
) -> Result<Profile, Error> {
    let name = format!("Sideroad {}", app_id.identifier);
    for profile in profiles.iter().filter(|profile| profile.name == name) {
        session.delete_profile(team, &profile.id).await?;
    }
    let request = ProfileRequest {
        name: &name,
        app_id: &app_id.id,
        certificates,
        devices,
    };
    let profile = session.create_profile(team, &request).await?;
    Ok(Profile::parse(
        profile.content.ok_or(Error::MissingProfile)?,
    )?)
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use sideroad_developer::testing::FakeDeveloper;

    use super::*;
    use crate::testing::{app, executable_with, profile, write_bundle};

    fn with_groups(groups: &[&str]) -> Vec<u8> {
        let groups = groups.iter().map(|g| Value::from(*g)).collect();
        executable_with(Dictionary::from_iter([
            (APP_GROUPS_ENTITLEMENT.to_owned(), Value::Array(groups)),
            ("aps-environment".to_owned(), "development".into()),
        ]))
    }

    #[test]
    fn plans_the_app_and_its_extensions() {
        let dir = tempfile::tempdir().unwrap();
        let app = app(dir.path());
        std::fs::write(
            app.executable().unwrap(),
            with_groups(&["group.shared", "other"]),
        )
        .unwrap();
        let extension = write_bundle(
            &app.path.join("PlugIns"),
            "S.appex",
            &[
                ("CFBundleIdentifier", "com.example.app.share"),
                ("CFBundleExecutable", "S"),
            ],
        );
        std::fs::write(extension.path.join("S"), crate::testing::executable())
            .unwrap();

        let alone = plan(&app, "TEAM", false, None).unwrap();
        assert_eq!(alone.len(), 1);
        assert_eq!(alone[0].path, PathBuf::new());
        assert_eq!(alone[0].name, "Example");
        assert_eq!(
            alone[0].app_groups,
            ["group.shared.TEAM", "group.com.example.app.TEAM"]
        );

        let all = plan(&app, "TEAM", true, Some(KnownApp::SideStore)).unwrap();
        assert_eq!(all[1].path, PathBuf::from("PlugIns/S.appex"));
        assert_eq!(all[1].name, "S");
        assert!(all[1].app_groups.is_empty());
        let alt_groups = &app.info().unwrap()["ALTAppGroups"];
        assert_eq!(alt_groups, &Value::Array(vec!["group.shared.TEAM".into()]));
    }

    #[test]
    fn keeps_a_group_that_is_already_the_own_one() {
        let dir = tempfile::tempdir().unwrap();
        let app = app(dir.path());
        let own = "group.com.example.app";
        std::fs::write(app.executable().unwrap(), with_groups(&[own])).unwrap();
        let apps = plan(&app, "TEAM", false, None).unwrap();
        assert_eq!(apps[0].app_groups, ["group.com.example.app.TEAM"]);
    }

    fn registration(identifier: &str, groups: &[&str]) -> AppRegistration {
        AppRegistration {
            path: PathBuf::from(identifier),
            identifier: identifier.to_owned(),
            name: "App".to_owned(),
            app_groups: groups.iter().map(|g| (*g).to_owned()).collect(),
            entitlements: Dictionary::from_iter([(
                "aps-environment".to_owned(),
                Value::from("development"),
            )]),
        }
    }

    async fn server() -> FakeDeveloper {
        let server = FakeDeveloper::start().await;
        server.set_profile_content(Some(profile("FREE000001", "com.a")));
        for serial in ["S1", "S2"] {
            server.insert(
                "certificates",
                json!({ "name": "Development", "serialNumber": serial }),
            );
        }
        server
    }

    fn sent(server: &FakeDeveloper, relationship: &str) -> usize {
        let created = server.last_created().unwrap();
        let data = &created["data"]["relationships"][relationship]["data"];
        data.as_array().unwrap().len()
    }

    #[tokio::test]
    async fn registers_the_apps_and_renews_their_profiles() {
        let server = server().await;
        let (session, team) = (server.session(), server.team());
        session.create_app_id(&team, "A", "com.a").await.unwrap();
        session
            .create_app_group(&team, "G", "group.old")
            .await
            .unwrap();
        for (platform, udid) in [("IOS", "1"), ("MAC_OS", "2")] {
            server.insert(
                "devices",
                json!({
                    "name": "Device", "udid": udid, "platform": platform,
                    "status": "ENABLED",
                }),
            );
        }
        for id in ["PUSH_NOTIFICATIONS", "ICLOUD", "HEALTHKIT"] {
            let key = if id == "HEALTHKIT" {
                "com.apple.developer.healthkit"
            } else {
                "aps-environment"
            };
            let entitlements = json!([{ "profileKey": key }]);
            server.insert_with_id(
                "capabilities",
                id,
                json!({ "entitlements": entitlements }),
            );
        }
        server.insert("profiles", json!({ "name": "Sideroad com.a" }));
        server.insert("profiles", json!({ "name": "Other" }));

        let apps = [
            registration("com.a", &["group.old", "group.new"]),
            registration("com.b", &[]),
        ];
        let profiles =
            register(&session, &team, &apps, Some("S2")).await.unwrap();
        assert_eq!(profiles.len(), 2);
        assert_eq!(profiles[&PathBuf::from("com.b")].team, "FREE000001");

        assert_eq!(session.app_groups(&team).await.unwrap().len(), 2);
        assert_eq!(session.app_ids(&team).await.unwrap().len(), 2);
        assert_eq!(sent(&server, "certificates"), 1);
        assert_eq!(sent(&server, "devices"), 1);
        let update = server.last_update().unwrap();
        let relationships = &update["data"]["relationships"];
        let enabled = &relationships["bundleIdCapabilities"]["data"];
        assert_eq!(enabled.as_array().unwrap().len(), 1);
        let mut names: Vec<_> = session
            .profiles(&team)
            .await
            .unwrap()
            .into_iter()
            .map(|p| p.name)
            .collect();
        names.sort();
        assert_eq!(names, ["Other", "Sideroad com.a", "Sideroad com.b"]);
    }

    #[tokio::test]
    async fn includes_every_certificate_without_the_signing_one() {
        let server = server().await;
        let apps = [registration("com.a", &[])];
        register(&server.session(), &server.team(), &apps, None)
            .await
            .unwrap();
        assert_eq!(sent(&server, "certificates"), 2);
    }

    #[tokio::test]
    async fn reports_profiles_without_content() {
        let server = server().await;
        server.set_profile_content(None);
        let apps = [registration("com.a", &[])];
        let result =
            register(&server.session(), &server.team(), &apps, None).await;
        assert!(matches!(result, Err(Error::MissingProfile)));
        server.set_profile_content(Some(b"invalid".to_vec()));
        let result =
            register(&server.session(), &server.team(), &apps, None).await;
        assert!(matches!(result, Err(Error::Profile(_))));
    }

    #[tokio::test]
    async fn reports_developer_errors() {
        let server = server().await;
        server.fail_with_status(500, "");
        let apps = [registration("com.a", &[])];
        let result =
            register(&server.session(), &server.team(), &apps, None).await;
        assert!(matches!(result, Err(Error::Developer(_))));
    }
}

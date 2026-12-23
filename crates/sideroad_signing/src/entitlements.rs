//! Entitlements of the apps: those the profile allows, adapted to each app,
//! and those the user adds.

use std::collections::BTreeMap;
use std::path::Path;

use plist::{Dictionary, Value};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("The entitlements of {0} couldn't be read")]
    Executable(
        std::path::PathBuf,
        #[source] apple_codesign_quick::CodeSignError,
    ),
    #[error("The entitlements file isn't a valid property list")]
    InvalidFile(#[source] Option<plist::Error>),
    #[error("The provisioning profile doesn't allow these entitlements: {}", .0.join(", "))]
    NotAllowed(Vec<String>),
}

const KEYCHAIN_GROUPS: &str = "keychain-access-groups";
const APP_GROUPS: &str = "com.apple.security.application-groups";
const APPLICATION_IDENTIFIER: &str = "application-identifier";
/// Entitlements whose value only the profile sets, such as the push
/// environment of its certificate.
const ENVIRONMENTS: [&str; 2] = [
    "aps-environment",
    "com.apple.developer.icloud-container-environment",
];
/// Entitlements that every app signed with a profile gets from it.
const FROM_PROFILE: [&str; 3] = [
    APPLICATION_IDENTIFIER,
    "com.apple.developer.team-identifier",
    "get-task-allow",
];

/// The entitlements of an app from those of its profile: wildcards become
/// its bundle identifier, and its keychain groups, read from its
/// `executable` entitlements, move to the team.
pub fn for_app(
    profile: &Dictionary,
    team: &str,
    identifier: &str,
    executable: Option<&Dictionary>,
) -> Dictionary {
    let mut entitlements = profile.clone();
    for value in entitlements.values_mut() {
        replace_wildcards(value, identifier);
    }
    let groups = executable
        .and_then(|e| e.get(KEYCHAIN_GROUPS))
        .or_else(|| entitlements.get(KEYCHAIN_GROUPS))
        .cloned();
    if let Some(groups) =
        groups.and_then(|groups| keychain_groups(&groups, team))
    {
        entitlements.insert(KEYCHAIN_GROUPS.into(), groups);
    }
    entitlements
}

/// The entitlements of an app signed with an imported profile: those of
/// its `executable` that the profile allows, so that it gets no other
/// capability, its app groups replaced through `app_groups`. Its App ID,
/// team and debugging come from the profile. Also returns the
/// entitlements removed.
pub fn allowed_for_app(
    profile: &Dictionary,
    team: &str,
    identifier: &str,
    executable: Option<&Dictionary>,
    app_groups: &AppGroups,
) -> (Dictionary, Vec<String>) {
    let mut entitlements = Dictionary::new();
    for key in FROM_PROFILE {
        if let Some(value) = profile.get(key) {
            let mut value = value.clone();
            replace_wildcards(&mut value, identifier);
            entitlements.insert(key.to_owned(), value);
        }
    }
    let mut removed = Vec::new();
    for (key, value) in executable.into_iter().flatten() {
        if FROM_PROFILE.contains(&key.as_str()) {
            continue;
        }
        let kept = match key.as_str() {
            KEYCHAIN_GROUPS => keychain_groups(value, team)
                .and_then(|groups| allowed(profile.get(key)?, &groups)),
            APP_GROUPS => app_groups.replace(value),
            _ if ENVIRONMENTS.contains(&key.as_str()) => {
                profile.get(key).cloned()
            }
            _ => profile.get(key).and_then(|allows| allowed(allows, value)),
        };
        match kept {
            Some(value) => {
                entitlements.insert(key.clone(), value);
            }
            None => removed.push(key.clone()),
        }
    }
    (entitlements, removed)
}

/// What signing with an imported profile changes in the entitlements of
/// the apps.
#[derive(Debug, PartialEq, Eq)]
pub struct ProfileChanges {
    /// Entitlements that the profile doesn't allow, in any of the apps.
    pub removed: Vec<String>,
    pub app_groups: AppGroups,
}

/// The changes of signing with the imported `profile` of `team` the apps
/// whose executables have these entitlements, the app first.
pub fn profile_changes(
    profile: &Dictionary,
    team: &str,
    executables: &[Option<Dictionary>],
) -> ProfileChanges {
    let app_groups =
        AppGroups::new(profile, executables.iter().map(Option::as_ref));
    let mut removed: Vec<String> = executables
        .iter()
        .flat_map(|executable| {
            // The identifier only fills wildcards: it doesn't change what
            // is removed.
            allowed_for_app(profile, team, "", executable.as_ref(), &app_groups)
                .1
        })
        .collect();
    removed.sort();
    removed.dedup();
    ProfileChanges {
        removed,
        app_groups,
    }
}

/// The app groups of an app and of its extensions, replaced by those of an
/// imported profile: the apps can't create theirs.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct AppGroups {
    /// The group of the profile that replaces each group of the apps.
    pub replacements: BTreeMap<String, String>,
    /// Groups of the apps left without one: the profile has fewer.
    pub removed: Vec<String>,
}

impl AppGroups {
    /// Replaces the `groups` of the apps (their executables' entitlements,
    /// the app first) with those of `profile`, in order. Groups that the
    /// profile has keep their place.
    pub fn new<'a>(
        profile: &Dictionary,
        executables: impl IntoIterator<Item = Option<&'a Dictionary>>,
    ) -> Self {
        let available: Vec<&str> = profile
            .get(APP_GROUPS)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_string)
            // A wildcard can't be a group.
            .filter(|group| !group.contains('*'))
            .collect();
        let mut groups: Vec<&str> = Vec::new();
        for entitlements in executables.into_iter().flatten() {
            let values = entitlements.get(APP_GROUPS).and_then(Value::as_array);
            for group in values.into_iter().flatten() {
                if let Some(group) = group.as_string()
                    && !groups.contains(&group)
                {
                    groups.push(group);
                }
            }
        }
        let mut result = Self::default();
        let mut free = available
            .iter()
            .filter(|group| !groups.contains(group))
            .copied();
        for &group in &groups {
            let replacement = if available.contains(&group) {
                Some(group)
            } else {
                free.next()
            };
            match replacement {
                Some(replacement) => {
                    result
                        .replacements
                        .insert(group.to_owned(), replacement.to_owned());
                }
                None => result.removed.push(group.to_owned()),
            }
        }
        result
    }

    /// Whether some group of the apps is replaced by another one.
    pub fn replaces_any(&self) -> bool {
        self.replacements.iter().any(|(group, by)| group != by)
    }

    /// The groups of an app, replaced, or `None` if none is left.
    fn replace(&self, groups: &Value) -> Option<Value> {
        let groups: Vec<Value> = groups
            .as_array()?
            .iter()
            .filter_map(Value::as_string)
            .filter_map(|group| self.replacements.get(group))
            .map(|group| Value::from(group.as_str()))
            .collect();
        (!groups.is_empty()).then_some(Value::Array(groups))
    }
}

/// The keychain groups of an app, moved to `team`. Only `TEAMID.group`
/// groups are allowed, such as `TEAMID.com.example.shared`; others like
/// `com.apple.token` are dropped.
fn keychain_groups(groups: &Value, team: &str) -> Option<Value> {
    let groups = groups
        .as_array()?
        .iter()
        .filter_map(Value::as_string)
        .filter_map(team_group)
        .map(|group| Value::from(format!("{team}.{group}")))
        .collect();
    Some(Value::Array(groups))
}

/// What the entitlement `allows` of a profile keeps of the `value` of an
/// app: the value, the strings of an array that it allows, or `None`.
/// Strings of the profile can have wildcards (`*`).
fn allowed(allows: &Value, value: &Value) -> Option<Value> {
    let strings = |value: &Value| -> Vec<String> {
        match value {
            Value::String(string) => vec![string.clone()],
            Value::Array(values) => values
                .iter()
                .filter_map(Value::as_string)
                .map(str::to_owned)
                .collect(),
            _ => Vec::new(),
        }
    };
    let patterns = strings(allows);
    let matches = |string: &str| {
        patterns
            .iter()
            .any(|pattern| crate::profile::matches_pattern(pattern, string))
    };
    match value {
        Value::String(string) => matches(string).then(|| value.clone()),
        Value::Array(values) if !patterns.is_empty() => {
            let kept: Vec<Value> = values
                .iter()
                .filter(|value| value.as_string().is_some_and(matches))
                .cloned()
                .collect();
            (!kept.is_empty()).then_some(Value::Array(kept))
        }
        Value::Boolean(false) => Some(value.clone()),
        Value::Boolean(true) => {
            (allows.as_boolean() == Some(true)).then(|| value.clone())
        }
        _ => (allows == value).then(|| value.clone()),
    }
}

/// The group of `TEAMID.group`, without its team.
fn team_group(group: &str) -> Option<&str> {
    let (team, group) = group.split_once('.')?;
    let is_team = team.len() == 10
        && team
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit());
    is_team.then_some(group)
}

fn replace_wildcards(value: &mut Value, identifier: &str) {
    match value {
        Value::String(string) if string.contains('*') => {
            *string = string.replace('*', identifier);
        }
        Value::Array(values) => values
            .iter_mut()
            .for_each(|value| replace_wildcards(value, identifier)),
        Value::Dictionary(values) => values
            .values_mut()
            .for_each(|value| replace_wildcards(value, identifier)),
        _ => {}
    }
}

/// The entitlements of the code signature of `executable`, if it has some.
pub fn read(executable: &Path) -> Result<Option<Dictionary>, Error> {
    apple_codesign_quick::read_macho_entitlements(executable)
        .map_err(|e| Error::Executable(executable.to_owned(), e))
}

/// Adds the entitlements of the file at `path` to `entitlements`: they
/// replace the same keys. Fails if the profile doesn't allow one, as the
/// device would refuse the app only once it is sent.
pub fn add_file(
    entitlements: &mut Dictionary,
    path: &Path,
    allowed: &Dictionary,
) -> Result<(), Error> {
    let added = Value::from_file(path)
        .map_err(|e| Error::InvalidFile(Some(e)))?
        .into_dictionary()
        .ok_or(Error::InvalidFile(None))?;
    let refused: Vec<String> = added
        .keys()
        .filter(|key| !allowed.contains_key(key))
        .cloned()
        .collect();
    if !refused.is_empty() {
        return Err(Error::NotAllowed(refused));
    }
    entitlements.extend(added);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::executable_with;

    fn dictionary(pairs: &[(&str, Value)]) -> Dictionary {
        pairs
            .iter()
            .map(|(key, value)| ((*key).to_owned(), value.clone()))
            .collect()
    }

    fn strings(values: &[&str]) -> Value {
        Value::Array(values.iter().map(|v| Value::from(*v)).collect())
    }

    #[test]
    fn adapts_the_profile_to_the_app() {
        let profile = dictionary(&[
            ("application-identifier", "TEAM000001.*".into()),
            (KEYCHAIN_GROUPS, strings(&["TEAM000001.*"])),
            (
                "nested",
                Value::Dictionary(dictionary(&[("a", "*".into())])),
            ),
            ("get-task-allow", true.into()),
        ]);
        let result = for_app(&profile, "TEAM000001", "com.a", None);
        assert_eq!(result["application-identifier"], "TEAM000001.com.a".into());
        assert_eq!(result[KEYCHAIN_GROUPS], strings(&["TEAM000001.com.a"]));
        assert_eq!(
            result["nested"].as_dictionary().unwrap()["a"],
            "com.a".into()
        );

        let executable = dictionary(&[(
            KEYCHAIN_GROUPS,
            strings(&["OLDTEAM001.shared", "com.apple.token", "lower00001.x"]),
        )]);
        let result =
            for_app(&profile, "TEAM000001", "com.a", Some(&executable));
        assert_eq!(result[KEYCHAIN_GROUPS], strings(&["TEAM000001.shared"]));

        let plain = dictionary(&[("get-task-allow", true.into())]);
        assert_eq!(for_app(&plain, "T", "com.a", None), plain);
    }

    #[test]
    fn reads_the_entitlements_of_executables() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x");
        let entitlements = dictionary(&[("get-task-allow", true.into())]);
        std::fs::write(&path, executable_with(entitlements.clone())).unwrap();
        assert_eq!(read(&path).unwrap(), Some(entitlements));
        std::fs::write(&path, crate::testing::executable()).unwrap();
        assert_eq!(read(&path).unwrap(), None);
        std::fs::write(&path, "not a Mach-O").unwrap();
        assert!(matches!(read(&path), Err(Error::Executable(..))));
    }

    #[test]
    fn adds_allowed_entitlements_from_a_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("e.plist");
        let allowed = dictionary(&[("a", 1.into()), ("b", 2.into())]);
        let mut entitlements = allowed.clone();
        Value::Dictionary(dictionary(&[("b", 3.into())]))
            .to_file_xml(&path)
            .unwrap();
        add_file(&mut entitlements, &path, &allowed).unwrap();
        assert_eq!(entitlements["b"], 3.into());
        assert_eq!(entitlements["a"], 1.into());

        Value::Dictionary(dictionary(&[("c", 3.into())]))
            .to_file_xml(&path)
            .unwrap();
        let error = add_file(&mut entitlements, &path, &allowed);
        assert!(matches!(error, Err(Error::NotAllowed(keys)) if keys == ["c"]));
        Value::Array(Vec::new()).to_file_xml(&path).unwrap();
        let error = add_file(&mut entitlements, &path, &allowed);
        assert!(matches!(error, Err(Error::InvalidFile(None))));
        std::fs::write(&path, "bad").unwrap();
        let error = add_file(&mut entitlements, &path, &allowed);
        assert!(matches!(error, Err(Error::InvalidFile(Some(_)))));
    }

    /// The profile of the example files: an App ID for one app, and
    /// wildcards for the rest.
    fn imported_profile() -> Dictionary {
        dictionary(&[
            (APPLICATION_IDENTIFIER, "TEAM000001.com.profile".into()),
            ("com.apple.developer.team-identifier", "TEAM000001".into()),
            ("get-task-allow", false.into()),
            ("aps-environment", "production".into()),
            ("com.apple.developer.associated-domains", "*".into()),
            (
                KEYCHAIN_GROUPS,
                strings(&["TEAM000001.*", "com.apple.token"]),
            ),
            (APP_GROUPS, strings(&["group.p.1", "group.p.2", "group.*"])),
            ("com.apple.developer.siri", true.into()),
            (
                "com.apple.developer.ubiquity-kvstore-identifier",
                "TEAM000001.*".into(),
            ),
            ("com.apple.developer.healthkit", true.into()),
            (
                "com.apple.developer.icloud-services",
                strings(&["CloudKit"]),
            ),
            ("count", 1.into()),
        ])
    }

    #[test]
    fn keeps_the_entitlements_of_the_app_that_the_profile_allows() {
        let profile = imported_profile();
        let app = dictionary(&[
            (APPLICATION_IDENTIFIER, "OLDTEAM001.com.app".into()),
            ("get-task-allow", true.into()),
            ("aps-environment", "development".into()),
            (
                "com.apple.developer.associated-domains",
                strings(&["applinks:example.com"]),
            ),
            (
                KEYCHAIN_GROUPS,
                strings(&["OLDTEAM001.com.app", "com.apple.token"]),
            ),
            (APP_GROUPS, strings(&["group.app.a", "group.app.b"])),
            ("com.apple.developer.siri", true.into()),
            (
                "com.apple.developer.ubiquity-kvstore-identifier",
                "OLDTEAM001.com.app".into(),
            ),
            (
                "com.apple.developer.icloud-services",
                strings(&["CloudDocuments"]),
            ),
            ("count", 1.into()),
            ("com.apple.developer.game-center", true.into()),
        ]);
        let groups = AppGroups::new(&profile, [Some(&app)]);
        let (result, removed) = allowed_for_app(
            &profile,
            "TEAM000001",
            "com.app",
            Some(&app),
            &groups,
        );
        let expected = dictionary(&[
            (APPLICATION_IDENTIFIER, "TEAM000001.com.profile".into()),
            ("com.apple.developer.team-identifier", "TEAM000001".into()),
            ("get-task-allow", false.into()),
            ("aps-environment", "production".into()),
            (
                "com.apple.developer.associated-domains",
                strings(&["applinks:example.com"]),
            ),
            (KEYCHAIN_GROUPS, strings(&["TEAM000001.com.app"])),
            (APP_GROUPS, strings(&["group.p.1", "group.p.2"])),
            ("com.apple.developer.siri", true.into()),
            ("count", 1.into()),
        ]);
        assert_eq!(result, expected);
        assert_eq!(
            removed,
            [
                "com.apple.developer.ubiquity-kvstore-identifier",
                "com.apple.developer.icloud-services",
                "com.apple.developer.game-center",
            ]
        );

        // Without entitlements of its own, an app only gets its identity.
        let (result, removed) =
            allowed_for_app(&profile, "TEAM000001", "com.app", None, &groups);
        assert_eq!(result.len(), 3);
        assert!(removed.is_empty());
    }

    #[test]
    fn reports_the_changes_of_all_the_apps() {
        let profile = imported_profile();
        let app = dictionary(&[
            ("com.apple.developer.game-center", true.into()),
            (APP_GROUPS, strings(&["group.app.a"])),
        ]);
        let extension = dictionary(&[
            ("com.apple.developer.game-center", true.into()),
            ("com.apple.developer.healthkit", true.into()),
            ("com.apple.developer.carplay", true.into()),
        ]);
        let changes = profile_changes(
            &profile,
            "TEAM000001",
            &[Some(app), None, Some(extension)],
        );
        assert_eq!(
            changes.removed,
            [
                "com.apple.developer.carplay",
                "com.apple.developer.game-center"
            ]
        );
        assert!(changes.app_groups.replaces_any());
    }

    #[test]
    fn checks_each_kind_of_value() {
        let yes = Value::from(true);
        let no = Value::from(false);
        assert_eq!(allowed(&yes, &yes), Some(yes.clone()));
        assert_eq!(allowed(&no, &yes), None);
        assert_eq!(allowed(&no, &no), Some(no.clone()));
        assert_eq!(allowed(&"x".into(), &yes), None);
        let one = Value::from(1);
        assert_eq!(allowed(&one, &one), Some(one.clone()));
        assert_eq!(allowed(&one, &2.into()), None);
        let wildcard = Value::from("TEAM000001.*");
        assert_eq!(allowed(&wildcard, &"OTHER.x".into()), None);
        assert_eq!(allowed(&wildcard, &strings(&["OTHER.x"])), None);
        // An array of strings against a value that has none.
        assert_eq!(allowed(&yes, &strings(&["a"])), None);
        assert_eq!(keychain_groups(&yes, "T"), None);
        assert_eq!(AppGroups::default().replace(&yes), None);
        let groups = AppGroups::default();
        let (empty, _) =
            allowed_for_app(&Dictionary::new(), "T", "x", None, &groups);
        assert!(empty.is_empty());
    }

    #[test]
    fn replaces_the_app_groups_in_order() {
        let profile = dictionary(&[(
            APP_GROUPS,
            strings(&["group.p.1", "group.p.2", "group.*", "group.app.x"]),
        )]);
        let app = dictionary(&[(
            APP_GROUPS,
            strings(&["group.app.a", "group.app.x", "group.app.b"]),
        )]);
        let extension = dictionary(&[(
            APP_GROUPS,
            strings(&["group.app.b", "group.app.c", "group.app.d"]),
        )]);
        let other = dictionary(&[(APP_GROUPS, true.into())]);
        let groups = AppGroups::new(
            &profile,
            [Some(&app), None, Some(&extension), Some(&other)],
        );
        let replacements = BTreeMap::from([
            ("group.app.a".to_owned(), "group.p.1".to_owned()),
            ("group.app.b".to_owned(), "group.p.2".to_owned()),
            ("group.app.x".to_owned(), "group.app.x".to_owned()),
        ]);
        assert_eq!(groups.replacements, replacements);
        assert_eq!(groups.removed, ["group.app.c", "group.app.d"]);
        assert!(groups.replaces_any());
        assert_eq!(groups.replace(&strings(&["group.app.c"])), None,);

        // The groups that the profile has stay.
        let same = AppGroups::new(
            &profile,
            [Some(&dictionary(&[(
                APP_GROUPS,
                strings(&["group.app.x"]),
            )]))],
        );
        assert!(!same.replaces_any());
        assert_eq!(
            AppGroups::new(&Dictionary::new(), [None]),
            AppGroups::default()
        );
    }
}

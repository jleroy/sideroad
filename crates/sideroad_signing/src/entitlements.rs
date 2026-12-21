//! Entitlements of the apps: those the profile allows, adapted to each app,
//! and those the user adds.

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
        .and_then(Value::as_array)
        .or_else(|| {
            entitlements.get(KEYCHAIN_GROUPS).and_then(Value::as_array)
        });
    if let Some(groups) = groups {
        // Only `TEAMID.group` groups are allowed, such as
        // `TEAMID.com.example.shared`; others like `com.apple.token` are
        // dropped.
        let groups = groups
            .iter()
            .filter_map(Value::as_string)
            .filter_map(team_group)
            .map(|group| Value::from(format!("{team}.{group}")))
            .collect();
        entitlements.insert(KEYCHAIN_GROUPS.into(), Value::Array(groups));
    }
    entitlements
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
}

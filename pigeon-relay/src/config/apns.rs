// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

use std::path::PathBuf;

/// APNs provider settings. Present only when every required variable is set.
#[derive(Clone)]
pub struct ApnsConfig {
    pub team_id: String,
    pub key_id: String,
    pub topic: String,
    pub host: String,
    pub key: ApnsKey,
}

#[derive(Clone)]
pub enum ApnsKey {
    Pem(String),
    Path(PathBuf),
}

/// A partial configuration logs the names of the missing variables. Key
/// material and other values are never logged.
pub(super) fn apns_config(lookup: &mut impl FnMut(&str) -> Option<String>) -> Option<ApnsConfig> {
    let mut var = |name: &str| lookup(name).filter(|value| !value.is_empty());
    let team_id = var("PIGEON_APNS_TEAM_ID");
    let key_id = var("PIGEON_APNS_KEY_ID");
    let topic = var("PIGEON_APNS_TOPIC");
    let key_pem = var("PIGEON_APNS_KEY_PEM");
    let key_path = var("PIGEON_APNS_KEY_PATH");
    let host = var("PIGEON_APNS_HOST");
    let missing = missing_apns_settings(
        team_id.is_some(),
        key_id.is_some(),
        topic.is_some(),
        key_pem.is_some() || key_path.is_some(),
    );
    if !missing.is_empty() {
        if missing.len() < 4 {
            eprintln!(
                "pigeon-relay: push gateway incomplete; missing {}",
                missing.join(", ")
            );
        }
        return None;
    }
    let key = match (key_pem, key_path) {
        (Some(inline), _) => ApnsKey::Pem(inline),
        (None, Some(path)) => ApnsKey::Path(PathBuf::from(path)),
        (None, None) => return None,
    };
    Some(ApnsConfig {
        team_id: team_id?,
        key_id: key_id?,
        topic: topic?,
        host: host.unwrap_or_else(|| "api.push.apple.com".into()),
        key,
    })
}

fn missing_apns_settings(team_id: bool, key_id: bool, topic: bool, key: bool) -> Vec<&'static str> {
    [
        (team_id, "PIGEON_APNS_TEAM_ID"),
        (key_id, "PIGEON_APNS_KEY_ID"),
        (topic, "PIGEON_APNS_TOPIC"),
        (key, "PIGEON_APNS_KEY_PEM or PIGEON_APNS_KEY_PATH"),
    ]
    .into_iter()
    .filter(|(present, _)| !present)
    .map(|(_, name)| name)
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_apns_settings_names_only_absent_variables() {
        assert!(missing_apns_settings(true, true, true, true).is_empty());
        assert_eq!(missing_apns_settings(false, false, false, false).len(), 4);
        assert_eq!(
            missing_apns_settings(true, true, true, false),
            ["PIGEON_APNS_KEY_PEM or PIGEON_APNS_KEY_PATH"]
        );
        assert_eq!(
            missing_apns_settings(true, false, true, true),
            ["PIGEON_APNS_KEY_ID"]
        );
    }
}

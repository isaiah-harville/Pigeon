// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

use std::path::PathBuf;
use std::time::Duration;

use serde::Serialize;

use super::{at_most, parse_u64, ConfigError};

/// The longest alert title or body an operator may set, in characters.
const MAX_ALERT_CHARS: usize = 120;

/// APNs provider settings. Present only when every required variable is set.
#[derive(Clone)]
pub struct ApnsConfig {
    pub team_id: String,
    pub key_id: String,
    pub topic: String,
    pub host: String,
    pub key: ApnsKey,
    pub alert: ApnsAlert,
}

/// The fixed text of every push. A relay that pushes to another app sets
/// its own; it must stay content-free, since it is the same for every
/// message.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ApnsAlert {
    pub title: String,
    pub body: String,
}

impl Default for ApnsAlert {
    fn default() -> Self {
        Self {
            title: "New message".into(),
            body: "Open Pigeon to read your message.".into(),
        }
    }
}

#[derive(Clone)]
pub enum ApnsKey {
    Pem(String),
    Path(PathBuf),
}

/// How a relay with a gateway pushes.
#[derive(Clone, Debug)]
pub struct PushConfig {
    pub min_interval: Duration,
    /// Days a registration is kept without being renewed.
    pub token_ttl_days: u64,
}

pub(super) fn push_config(
    lookup: &mut impl FnMut(&str) -> Option<String>,
) -> Result<PushConfig, ConfigError> {
    const TTL_VARIABLE: &str = "PIGEON_APNS_TOKEN_TTL_DAYS";
    let min_interval = parse_u64(lookup, "PIGEON_APNS_MIN_INTERVAL_SECS", 30)?;
    let token_ttl_days = parse_u64(lookup, TTL_VARIABLE, 90)?;
    at_most(
        TTL_VARIABLE,
        token_ttl_days,
        365,
        "must be at most one year",
    )?;
    Ok(PushConfig {
        min_interval: Duration::from_secs(min_interval),
        token_ttl_days,
    })
}

/// A partial configuration logs the names of the missing variables. Key
/// material and other values are never logged.
pub(super) fn apns_config(
    lookup: &mut impl FnMut(&str) -> Option<String>,
) -> Result<Option<ApnsConfig>, ConfigError> {
    let alert = apns_alert(lookup)?;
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
        return Ok(None);
    }
    let (Some(team_id), Some(key_id), Some(topic)) = (team_id, key_id, topic) else {
        return Ok(None);
    };
    let key = match (key_pem, key_path) {
        (Some(inline), _) => ApnsKey::Pem(inline),
        (None, Some(path)) => ApnsKey::Path(PathBuf::from(path)),
        (None, None) => return Ok(None),
    };
    Ok(Some(ApnsConfig {
        team_id,
        key_id,
        topic,
        host: host.unwrap_or_else(|| "api.push.apple.com".into()),
        key,
        alert,
    }))
}

fn apns_alert(lookup: &mut impl FnMut(&str) -> Option<String>) -> Result<ApnsAlert, ConfigError> {
    let default = ApnsAlert::default();
    Ok(ApnsAlert {
        title: alert_text(lookup, "PIGEON_APNS_ALERT_TITLE", default.title)?,
        body: alert_text(lookup, "PIGEON_APNS_ALERT_BODY", default.body)?,
    })
}

fn alert_text(
    lookup: &mut impl FnMut(&str) -> Option<String>,
    variable: &'static str,
    default: String,
) -> Result<String, ConfigError> {
    let Some(text) = lookup(variable).filter(|text| !text.is_empty()) else {
        return Ok(default);
    };
    if text.chars().count() > MAX_ALERT_CHARS || text.chars().any(char::is_control) {
        return Err(ConfigError::new(
            variable,
            "must be at most 120 printable characters, the same for every message",
        ));
    }
    Ok(text)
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

    fn alert(variables: &[(&str, &str)]) -> Result<ApnsAlert, ConfigError> {
        apns_alert(&mut |name| {
            variables
                .iter()
                .find(|(variable, _)| *variable == name)
                .map(|(_, value)| (*value).to_owned())
        })
    }

    #[test]
    fn alert_text_defaults_to_pigeons_and_takes_an_operators_own() {
        assert_eq!(alert(&[]), Ok(ApnsAlert::default()));
        assert_eq!(
            alert(&[
                ("PIGEON_APNS_ALERT_TITLE", ""),
                ("PIGEON_APNS_ALERT_BODY", "")
            ]),
            Ok(ApnsAlert::default())
        );
        assert_eq!(
            alert(&[
                ("PIGEON_APNS_ALERT_TITLE", "Acme Chat"),
                ("PIGEON_APNS_ALERT_BODY", "You have a new message."),
            ]),
            Ok(ApnsAlert {
                title: "Acme Chat".into(),
                body: "You have a new message.".into(),
            })
        );
    }

    #[test]
    fn alert_text_must_be_short_and_printable() {
        for (variable, value) in [
            ("PIGEON_APNS_ALERT_TITLE", "x".repeat(MAX_ALERT_CHARS + 1)),
            ("PIGEON_APNS_ALERT_BODY", "line one\nline two".into()),
        ] {
            let refused = alert(&[(variable, value.as_str())]).unwrap_err();
            assert_eq!(refused.variable(), variable);
        }
        assert!(alert(&[("PIGEON_APNS_ALERT_BODY", &"é".repeat(MAX_ALERT_CHARS))]).is_ok());
    }
}

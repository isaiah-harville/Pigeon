// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! The wake directory a host app shares with the process that drains its
//! mailbox while the app is suspended: `wake.json`, what that process needs
//! besides the root seed, and `spool/`, the [`Spool`] it fills. Nothing here
//! is secret; the root seed lives in the platform key store.

use std::fs;
use std::io;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::client::{validate_relays, Client};
use crate::relay::PushToken;
use crate::spool::Spool;
use crate::vault::write_durably;

const SETTINGS_FILE: &str = "wake.json";
const SPOOL_DIR: &str = "spool";

/// What a drain without the vault needs to know.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WakeSettings {
    /// The relays this user advertises, the only ones that push to it.
    pub relays: Vec<String>,
    /// Relays this user stopped advertising that contacts may still use. They
    /// are read, and never given the push token.
    pub draining: Vec<String>,
    pub push_token: Option<PushToken>,
    /// A PEM CA to trust for relay TLS besides the WebPKI roots.
    pub relay_ca_file: Option<String>,
}

impl WakeSettings {
    pub fn of(
        client: &Client,
        push_token: Option<PushToken>,
        relay_ca_file: Option<String>,
    ) -> Self {
        let mut draining = client.reading_relays();
        draining.retain(|relay| client.is_draining(relay));
        Self {
            relays: client.relays().to_vec(),
            draining,
            push_token,
            relay_ca_file,
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SettingsFile {
    relays: Vec<String>,
    #[serde(default)]
    draining: Vec<String>,
    push_token: Option<String>,
    relay_ca_file: Option<String>,
}

pub struct WakeDir {
    dir: PathBuf,
}

impl WakeDir {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    pub fn spool(&self) -> Spool {
        Spool::new(self.dir.join(SPOOL_DIR))
    }

    /// Makes the spool and replaces `wake.json`. Returns once it is on
    /// stable storage, so a drain never reads half of it.
    pub fn save(&self, settings: &WakeSettings) -> io::Result<()> {
        fs::create_dir_all(self.dir.join(SPOOL_DIR))?;
        let file = SettingsFile {
            relays: settings.relays.clone(),
            draining: settings.draining.clone(),
            push_token: settings
                .push_token
                .as_ref()
                .map(|token| token.as_str().to_owned()),
            relay_ca_file: settings.relay_ca_file.clone(),
        };
        let json = serde_json::to_vec(&file).expect("wake settings always serialize");
        let target = self.dir.join(SETTINGS_FILE);
        write_durably(&target.with_extension("json.tmp"), &target, &json)
    }

    /// The saved settings, or `None` before the first [`WakeDir::save`].
    pub fn load(&self) -> io::Result<Option<WakeSettings>> {
        let path = self.dir.join(SETTINGS_FILE);
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        let invalid = |why: String| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "{} is not valid wake settings: {why}. Write it again with the app's client",
                    path.display()
                ),
            )
        };
        let file: SettingsFile =
            serde_json::from_slice(&bytes).map_err(|error| invalid(error.to_string()))?;
        for relays in [&file.relays, &file.draining] {
            validate_relays(relays).map_err(|error| invalid(error.to_string()))?;
        }
        let push_token = file
            .push_token
            .as_deref()
            .map(PushToken::parse)
            .transpose()
            .map_err(|error| invalid(error.to_string()))?;
        Ok(Some(WakeSettings {
            relays: file.relays,
            draining: file.draining,
            push_token,
            relay_ca_file: file.relay_ca_file,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings() -> WakeSettings {
        WakeSettings {
            relays: vec!["wss://relay.example/ws".into()],
            draining: vec!["wss://old.example/ws".into()],
            push_token: Some(PushToken::parse("a1b2").unwrap()),
            relay_ca_file: Some("/ca.pem".into()),
        }
    }

    #[test]
    fn saved_settings_load_back_and_the_spool_lives_beside_them() {
        let dir = tempfile::tempdir().unwrap();
        let wake = WakeDir::new(dir.path().join("wake"));
        assert_eq!(wake.load().unwrap(), None);

        wake.save(&settings()).unwrap();
        assert_eq!(wake.load().unwrap(), Some(settings()));
        wake.spool().store(b"sealed").unwrap();
        assert!(dir.path().join("wake/spool").is_dir());
    }

    #[test]
    fn settings_written_before_dropped_relays_were_listed_still_load() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join(SETTINGS_FILE),
            r#"{"relays": ["wss://relay.example/ws"], "push_token": null, "relay_ca_file": null}"#,
        )
        .unwrap();
        let settings = WakeDir::new(dir.path().to_path_buf())
            .load()
            .unwrap()
            .unwrap();
        assert!(settings.draining.is_empty());
    }

    #[test]
    fn altered_settings_are_refused_with_the_file_named() {
        let dir = tempfile::tempdir().unwrap();
        let wake = WakeDir::new(dir.path().to_path_buf());
        for altered in [
            r#"{"relays": ["https://relay.example"], "push_token": null, "relay_ca_file": null}"#,
            r#"{"relays": [], "push_token": "not hex", "relay_ca_file": null}"#,
            r#"{"relays": [], "push_token": null, "relay_ca_file": null, "seed": "00"}"#,
            "{",
        ] {
            fs::write(dir.path().join(SETTINGS_FILE), altered).unwrap();
            let error = wake.load().unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::InvalidData, "{altered}");
            assert!(error.to_string().contains(SETTINGS_FILE));
        }
    }
}

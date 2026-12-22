// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! A `create` that a crash cut short can be run again, and never replaces an
//! identity someone may be using.

use std::path::PathBuf;

use super::*;
use crate::vault::VaultError;

const RELAY: &str = "wss://a.relay.example/ws";

fn create(dir: &Path, passphrase: &str) -> Result<Client, ClientError> {
    let vault = Vault::create(dir, passphrase, TEST_COST)?;
    Client::create(Arc::new(vault), "Alice", vec![RELAY.into()])
}

fn open(dir: &Path, passphrase: &str) -> Result<Client, ClientError> {
    Client::open(Arc::new(Vault::open(dir, passphrase)?))
}

fn sealed(dir: &Path, label: &str) -> PathBuf {
    dir.join(format!("{label}.sealed"))
}

/// Files `create` had written when a crash stopped it, by the build that
/// wrote the root key first and by this one, which writes it last.
const CRASHES: [&[&str]; 6] = [
    &[],
    &["identity.mldsa65"],
    &["identity.mldsa65", "identity.mls.mldsa65"],
    &["directory"],
    &["directory", "identity.mls.mldsa65"],
    &["identity.mls.mldsa65"],
];

#[test]
fn a_create_a_crash_cut_short_can_be_run_again() {
    for kept in CRASHES {
        let dir = tempfile::tempdir().unwrap();
        drop(create(dir.path(), "first").unwrap());
        for label in ["directory", "identity.mldsa65", "identity.mls.mldsa65"] {
            if !kept.contains(&label) {
                std::fs::remove_file(sealed(dir.path(), label)).unwrap();
            }
        }

        assert!(!Vault::exists(dir.path()), "{kept:?}");
        assert!(
            matches!(
                open(dir.path(), "first"),
                Err(ClientError::Vault(VaultError::NotInitialized))
            ),
            "{kept:?}"
        );
        let created = create(dir.path(), "second").unwrap();
        let identity = created.public_identity();
        drop(created);
        let reopened = open(dir.path(), "second").unwrap();
        assert_eq!(reopened.public_identity(), identity);
        assert_eq!(
            (reopened.name(), reopened.relays()),
            ("Alice", &[RELAY.to_owned()][..])
        );
    }
}

#[test]
fn create_never_replaces_an_identity_in_use() {
    for lost in [None, Some("identity.mls.mldsa65"), Some("identity.mldsa65")] {
        let dir = tempfile::tempdir().unwrap();
        let mut alice = create(dir.path(), "pw").unwrap();
        let bob_dir = tempfile::tempdir().unwrap();
        let bob = client(bob_dir.path(), "Bob", "wss://b.relay.example/ws");
        alice
            .add_contact(&card::qr_payload(&bob.card().unwrap()), true)
            .unwrap();
        drop(alice);
        if let Some(label) = lost {
            std::fs::remove_file(sealed(dir.path(), label)).unwrap();
        }
        let files = || {
            let mut files: Vec<_> = std::fs::read_dir(dir.path())
                .unwrap()
                .map(|entry| entry.unwrap().path())
                .map(|path| (path.clone(), std::fs::read(path).unwrap()))
                .collect();
            files.sort();
            files
        };
        let before = files();

        assert!(
            matches!(
                create(dir.path(), "pw"),
                Err(ClientError::Vault(VaultError::AlreadyExists))
            ),
            "{lost:?}"
        );
        assert_eq!(files(), before, "{lost:?}");
    }
}

#[test]
fn a_fresh_identity_that_did_nothing_yet_is_not_replaced() {
    let dir = tempfile::tempdir().unwrap();
    drop(create(dir.path(), "pw").unwrap());
    assert!(matches!(
        create(dir.path(), "pw"),
        Err(ClientError::Vault(VaultError::AlreadyExists))
    ));
    assert!(open(dir.path(), "pw").is_ok());
}

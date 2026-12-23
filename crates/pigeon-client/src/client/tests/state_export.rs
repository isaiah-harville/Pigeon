// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Moving a client to another device: the copy goes on where this one
//! stopped, and this one does not go on beside it.

use super::host_keys::{DeviceKeys, VAULT_KEY};
use super::*;
use crate::vault::{Secret, crash};

fn import(dir: &Path, state: &[u8]) -> Result<Client, ClientError> {
    Client::import_state(dir, Secret::HostKey(&VAULT_KEY), None, state)
}

#[test]
fn a_moved_client_goes_on_and_the_old_one_does_not() {
    let (a_dir, b_dir, new_dir) = (
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
    );
    let (mut alice, mut bob) = paired(a_dir.path(), b_dir.path());
    let to_bob = alice.resolve("Bob").unwrap();
    alice.send_text(&to_bob, "written on the old one").unwrap();
    send_unread(&mut bob, &mut alice, "read on the new one");

    let state = alice.export_state().unwrap();
    assert!(matches!(
        alice.send_text(&to_bob, "too late"),
        Err(ClientError::Exported)
    ));
    assert!(matches!(alice.set_name("Al"), Err(ClientError::Exported)));
    drop(alice);
    let mut old = reopen(a_dir.path());
    assert!(old.is_exported(), "a relaunch changes nothing");
    assert_eq!(*old.export_state().unwrap(), *state);
    let envelope = decode(&bob.pending_deposits().unwrap()[0]);
    assert_eq!(old.receive(&envelope).disposition(), Disposition::Retry);

    let mut new = import(new_dir.path(), &state).unwrap();
    assert!(!new.is_exported());
    assert_eq!(new.member_id(), old.member_id());
    assert_eq!(new.contacts(), old.contacts());
    let here = drain(&mut new);
    assert!(
        here.iter()
            .filter_map(message)
            .any(|m| m == ("Bob", "read on the new one", false))
    );
    let there = settle(&mut new, &mut bob);
    assert!(
        there
            .iter()
            .filter_map(message)
            .any(|m| m == ("Alice", "written on the old one", false))
    );
    new.send_text(&to_bob, "from the new one").unwrap();
    let there = settle(&mut new, &mut bob);
    assert!(
        there
            .iter()
            .filter_map(message)
            .any(|m| m == ("Alice", "from the new one", false))
    );
    drop(new);
    Client::open(Arc::new(
        Vault::open_with_key(new_dir.path(), &VAULT_KEY).unwrap(),
    ))
    .unwrap();
}

#[test]
fn a_cancelled_export_lets_the_old_client_go_on() {
    let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (mut alice, mut bob) = paired(a_dir.path(), b_dir.path());
    alice.export_state().unwrap();
    let _ = alice.set_name("Never saved");
    drop(alice);
    let mut alice = reopen(a_dir.path());
    alice.cancel_export().unwrap();
    assert_eq!(alice.name(), "Alice");
    let to_bob = alice.resolve("Bob").unwrap();
    alice.send_text(&to_bob, "changed my mind").unwrap();
    assert!(
        settle(&mut alice, &mut bob)
            .iter()
            .filter_map(message)
            .any(|m| m == ("Alice", "changed my mind", false))
    );
}

#[test]
fn a_state_that_does_not_fit_leaves_no_vault_behind() {
    let (a_dir, new_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut alice = client(a_dir.path(), "Alice", "wss://a.relay.example/ws");
    let state = alice.export_state().unwrap();
    for damaged in [&b"nonsense"[..], &state[..state.len() / 2], &[]] {
        assert!(import(new_dir.path(), damaged).is_err());
        assert!(!Vault::exists(new_dir.path()));
    }
    assert!(matches!(
        Client::import_state(
            new_dir.path(),
            Secret::HostKey(&VAULT_KEY),
            Some(DeviceKeys::new(9)),
            &state
        ),
        Err(ClientError::Vault(VaultError::IdentityMismatch))
    ));
    assert!(!Vault::exists(new_dir.path()));

    import(new_dir.path(), &state).unwrap();
    assert!(matches!(
        import(new_dir.path(), &state),
        Err(ClientError::Vault(VaultError::AlreadyExists))
    ));
}

#[test]
fn a_host_that_holds_the_keys_moves_them_itself() {
    let (a_dir, b_dir, new_dir) = (
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
    );
    let keys = DeviceKeys::new(3);
    let vault = Vault::create_with_key(a_dir.path(), &VAULT_KEY).unwrap();
    let mut alice = Client::create_with_host_keys(
        Arc::new(vault),
        keys.clone(),
        "Alice",
        vec!["wss://a.relay.example/ws".into()],
    )
    .unwrap();
    let mut bob = client(b_dir.path(), "Bob", "wss://b.relay.example/ws");
    alice
        .add_contact(&card::qr_payload(&bob.card().unwrap()), true)
        .unwrap();
    bob.add_contact(&card::qr_payload(&alice.card().unwrap()), true)
        .unwrap();
    settle(&mut alice, &mut bob);
    let state = alice.export_state().unwrap();

    assert!(matches!(
        import(new_dir.path(), &state),
        Err(ClientError::Vault(VaultError::NeedsHostIdentity))
    ));
    let secret = Secret::HostKey(&VAULT_KEY);
    let mut new = Client::import_state(new_dir.path(), secret, Some(keys), &state).unwrap();
    let to_bob = new.resolve("Bob").unwrap();
    new.send_text(&to_bob, "same keys, new phone").unwrap();
    assert!(
        settle(&mut new, &mut bob)
            .iter()
            .filter_map(message)
            .any(|m| m == ("Alice", "same keys, new phone", false))
    );
}

#[test]
fn an_import_killed_at_any_write_starts_over() {
    let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (mut alice, _bob) = paired(a_dir.path(), b_dir.path());
    let state = alice.export_state().unwrap();
    for steps in 0.. {
        let dir = tempfile::tempdir().unwrap();
        let (imported, crashed) = crash::after(steps, || import(dir.path(), &state).map(drop));
        let new = match imported {
            Ok(()) => Client::open(Arc::new(
                Vault::open_with_key(dir.path(), &VAULT_KEY).unwrap(),
            )),
            Err(_) => {
                assert!(!Vault::exists(dir.path()), "{steps}");
                import(dir.path(), &state)
            }
        };
        let new = new.unwrap_or_else(|error| panic!("{steps}: {error}"));
        assert_eq!(new.contacts(), alice.contacts(), "{steps}");
        if !crashed {
            assert!(steps > 5, "an import takes only {steps} writes");
            return;
        }
    }
}

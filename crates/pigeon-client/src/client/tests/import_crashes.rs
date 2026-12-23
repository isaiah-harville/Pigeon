// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! An app killed at any write while its state moves into the SDK, or while the
//! SDK first takes that state apart, loses nothing and never runs it twice.

use std::sync::Arc;

use pigeon_core::{ClientCommand, MemoryStateStore, WholeStateStore, wire_proto as proto};
use prost::Message as _;
use sha2::{Digest, Sha256};

use super::app_state::{AppCore, Fixture, Person, VAULT_KEY, bob_mailbox, fixture, text_of};
use super::crashes::copy;
use super::*;
use crate::vault::crash;

fn open(dir: &Path, person: &Person) -> Client {
    let vault = Vault::open_with_key(dir, &VAULT_KEY).unwrap();
    Client::open_with_host_keys(Arc::new(vault), Arc::new(person.keys())).unwrap()
}

/// Sends `text` to Bob, who still runs the released app, and returns every
/// text he reads.
fn read_by_bob(client: &mut Client, bob: &Person, text: &str, id: &str) -> Vec<String> {
    let mut state = proto::ClientCheckpoint::decode(bob.checkpoint().bytes.as_slice()).unwrap();
    state.generation = 1;
    let bytes = state.encode_to_vec();
    let mut store = MemoryStateStore::default();
    let sha256 = Sha256::digest(&bytes).into();
    store
        .replace(
            0,
            pigeon_core::SealedCheckpoint {
                generation: 1,
                sha256,
                bytes,
            },
        )
        .unwrap();
    let mut released = AppCore::new(store, bob.keys()).unwrap();
    let to_bob = client.resolve("Bob").unwrap();
    client
        .send_message(&to_bob, &text.into(), None, Some(id))
        .unwrap();
    let mut texts = Vec::new();
    for deposit in client.pending_deposits().unwrap() {
        let inbound = crate::route::inbound(&decode(&deposit), &bob_mailbox(bob)).unwrap();
        let command =
            ClientCommand::apply_pairwise_control(inbound.request_id, inbound.payload).unwrap();
        let applied = released.execute(command).unwrap();
        texts.extend(applied.events.iter().filter_map(text_of));
    }
    texts
}

#[test]
fn an_import_killed_at_any_write_leaves_the_app_whole_or_finishes() {
    let Fixture {
        alice,
        bob,
        waiting_text,
    } = fixture();
    for steps in 0.. {
        let dir = tempfile::tempdir().unwrap();
        let store = alice.store();
        let before = store.held();
        let (imported, crashed) =
            crash::after(steps, || alice.import(dir.path(), &store).map(drop));

        if store.held() == before {
            assert!(imported.is_err(), "{steps}");
            assert!(AppCore::new(store.clone(), alice.keys()).is_ok(), "{steps}");
            assert!(!Vault::exists(dir.path()), "{steps}");
        } else {
            assert!(
                AppCore::new(store.clone(), alice.keys()).is_err(),
                "{steps}"
            );
        }
        let mut client = match imported {
            Ok(()) => open(dir.path(), &alice),
            Err(_) => alice
                .import(dir.path(), &store)
                .unwrap_or_else(|error| panic!("{steps}: {error}")),
        };
        let texts = read_by_bob(&mut client, &bob, "Sent by the SDK", &new_uuid());
        assert_eq!(texts, [waiting_text.as_str(), "Sent by the SDK"], "{steps}");
        drop(client);
        assert_eq!(open(dir.path(), &alice).contacts().len(), 1);
        if !crashed {
            assert!(steps > 5, "an import takes only {steps} writes");
            return;
        }
    }
}

#[test]
fn an_import_gives_each_chat_its_own_file_before_the_user_writes() {
    let alice = fixture().alice;
    let dir = tempfile::tempdir().unwrap();
    let mut client = alice.import(dir.path(), &alice.store()).unwrap();
    let files = || {
        let names = std::fs::read_dir(dir.path()).unwrap();
        let mut names: Vec<_> = names.map(|entry| entry.unwrap().file_name()).collect();
        names.sort();
        names
    };
    let before = files();
    let to_bob = client.resolve("Bob").unwrap();
    client.send_text(&to_bob, "hello").unwrap();
    let after = files();
    let replaced = after.iter().filter(|name| !before.contains(name)).count();
    assert_eq!((before.len(), replaced), (after.len(), 1));
}

#[test]
fn the_first_send_after_an_import_can_be_killed_at_any_write() {
    let Fixture {
        alice,
        bob,
        waiting_text,
    } = fixture();
    let imported = tempfile::tempdir().unwrap();
    drop(alice.import(imported.path(), &alice.store()).unwrap());
    let id = new_uuid();
    for steps in 0.. {
        let dir = copy(imported.path());
        let mut client = open(dir.path(), &alice);
        let (_, crashed) = crash::after(steps, || {
            let to_bob = client.resolve("Bob").unwrap();
            client.send_message(&to_bob, &"once".into(), None, Some(&id))
        });
        drop(client);

        let mut client = open(dir.path(), &alice);
        let texts = read_by_bob(&mut client, &bob, "once", &id);
        assert_eq!(texts, [waiting_text.as_str(), "once"], "{steps}");
        assert_eq!(client.groups().unwrap()[0].name, "Birds");
        if !crashed {
            assert!(steps >= 2, "the send took only {steps} writes");
            return;
        }
    }
}

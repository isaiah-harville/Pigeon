// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Importing what the iOS app keeps, from state the app itself wrote.

use base64::engine::general_purpose::STANDARD;
use pigeon_core::{
    Error as CoreError, IdentityPurpose, MemoryStateStore, SealedCheckpoint, StorageError,
    WholeStateStore,
};

use super::app_state::*;
use super::*;
use crate::client::import::{ImportError, ImportedContact};
use crate::directory::Blocked;
use crate::vault::VaultError;

#[test]
fn an_imported_app_keeps_its_identity_contacts_blocks_and_groups() {
    let alice = fixture().alice;
    let dir = tempfile::tempdir().unwrap();

    let client = alice.import(dir.path(), &alice.store()).unwrap();

    let root = alice.keys().key(&IdentityPurpose::Root).unwrap();
    assert_eq!(client.public_identity(), root.public_key());
    assert_eq!(
        (client.name(), client.relays()),
        ("Alice", &alice.relays[..])
    );
    let bob = client.resolve("Bob").unwrap();
    assert_eq!(bob.relationship, Relationship::Contact);
    assert_eq!(bob.trust, TrustLevel::VerifiedInPerson);
    assert_eq!(client.blocked()[0].name, "Mallory");
    assert_eq!(client.groups().unwrap()[0].name, "Birds");
    drop(client);
    assert!(Vault::exists(dir.path()));
    let vault = Vault::open_with_key(dir.path(), &VAULT_KEY).unwrap();
    let reopened = Client::open_with_host_keys(Arc::new(vault), Arc::new(alice.keys())).unwrap();
    assert_eq!(reopened.contacts(), [bob]);
}

#[test]
fn an_imported_app_chats_with_a_contact_who_still_runs_the_released_app() {
    let Fixture {
        alice,
        bob,
        waiting_text,
    } = fixture();
    let dir = tempfile::tempdir().unwrap();
    let mut client = alice.import(dir.path(), &alice.store()).unwrap();
    let mut store = MemoryStateStore::default();
    store
        .replace(0, {
            let mut state =
                proto::ClientCheckpoint::decode(bob.checkpoint().bytes.as_slice()).unwrap();
            state.generation = 1;
            let bytes = state.encode_to_vec();
            SealedCheckpoint {
                generation: 1,
                sha256: Sha256::digest(&bytes).into(),
                bytes,
            }
        })
        .unwrap();
    let mut released = AppCore::new(store, bob.keys()).unwrap();
    let to_bob = client.resolve("Bob").unwrap();
    client.send_text(&to_bob, "Sent by the SDK").unwrap();

    let mut texts = Vec::new();
    for deposit in client.pending_deposits().unwrap() {
        let inbound =
            crate::route::inbound(&decode(&deposit), &bob_mailbox(&bob)).expect("addressed to Bob");
        let applied = released
            .execute(
                ClientCommand::apply_pairwise_control(inbound.request_id, inbound.payload).unwrap(),
            )
            .unwrap();
        texts.extend(applied.events.iter().filter_map(text_of));
        client.deposit_confirmed(&deposit.item_id);
    }
    assert_eq!(texts, [waiting_text.as_str(), "Sent by the SDK"]);

    drain(&mut client);
    let reply = send_from_app(&mut released, client.member_id(), "Sent by the app").unwrap();
    let received = client.receive(&frame(&client, reply));
    assert_eq!(received.disposition(), Disposition::Consumed);
    assert_eq!(
        drain(&mut client).iter().find_map(message),
        Some(("Bob", "Sent by the app", false))
    );
}

#[test]
fn the_old_code_can_neither_go_on_nor_start_again_after_an_import() {
    let alice = fixture().alice;
    let store = alice.store();
    let mut running = AppCore::new(store.clone(), alice.keys()).unwrap();
    let dir = tempfile::tempdir().unwrap();

    let client = alice.import(dir.path(), &store).unwrap();

    let bob = client.contacts()[0].member().unwrap();
    assert!(matches!(
        send_from_app(&mut running, bob, "two copies"),
        Err(CoreError::Persistence(StorageError::Conflict))
    ));
    assert!(matches!(
        AppCore::new(store.clone(), alice.keys()),
        Err(CoreError::UnsupportedVersion { .. })
    ));
    drop(client);
    let elsewhere = tempfile::tempdir().unwrap();
    assert!(matches!(
        alice.import(elsewhere.path(), &store),
        Err(ImportError::AlreadyImported)
    ));
    assert!(matches!(
        alice.import(dir.path(), &store),
        Err(ImportError::Client(ClientError::Vault(
            VaultError::AlreadyExists
        )))
    ));
}

#[test]
fn an_old_client_that_moved_on_during_the_import_stops_it() {
    struct Racing(AppStore, AppCore<AppStore>, MemberId);
    impl WholeStateStore for Racing {
        fn load(&self) -> Result<Option<SealedCheckpoint>, StorageError> {
            self.0.load()
        }
        fn replace(&mut self, expected: u64, next: SealedCheckpoint) -> Result<(), StorageError> {
            send_from_app(&mut self.1, self.2, "still here").unwrap();
            self.0.replace(expected, next)
        }
    }
    let alice = fixture().alice;
    let store = alice.store();
    let core = AppCore::new(store.clone(), alice.keys()).unwrap();
    let bob = card::verify(&alice.imported().contacts[0].card)
        .unwrap()
        .member_id;
    let dir = tempfile::tempdir().unwrap();

    let raced = Client::import(
        dir.path(),
        &VAULT_KEY,
        Arc::new(alice.keys()),
        &mut Racing(store.clone(), core, bob),
        alice.imported(),
    );

    assert!(matches!(
        raced,
        Err(ImportError::Store(StorageError::Conflict))
    ));
    assert!(!Vault::exists(dir.path()));
    assert!(AppCore::new(store.clone(), alice.keys()).is_ok());
    assert!(alice.import(dir.path(), &store).is_ok());
}

#[test]
fn a_refused_import_leaves_the_app_as_it_was_and_can_be_run_again() {
    let alice = fixture().alice;
    let store = alice.store();
    let before = store.held();
    let dir = tempfile::tempdir().unwrap();
    let mut wrong_key = alice.clone();
    let mls = "identity.mls.mldsa65.seed".to_owned();
    wrong_key
        .seeds
        .insert(mls.clone(), STANDARD.encode([3; 32]));
    let mut no_mls_key = alice.clone();
    no_mls_key.seeds.remove(&mls);
    let mut bad_card = alice.clone();
    bad_card.state.contacts[0].contact_card = STANDARD.encode(b"not a card");

    let refused = |person: &Person, store: &AppStore| {
        let error = person.import(dir.path(), store).err().expect("refused");
        assert_eq!(store.held(), before);
        assert!(!Vault::exists(dir.path()));
        error
    };
    assert!(matches!(
        refused(&wrong_key, &store),
        ImportError::Client(ClientError::Vault(VaultError::IdentityMismatch))
    ));
    assert!(
        matches!(refused(&no_mls_key, &store), ImportError::Client(error) if error.needs_keys())
    );
    assert!(matches!(
        refused(&bad_card, &store),
        ImportError::Client(ClientError::Card(_))
    ));
    assert!(matches!(
        refused(&alice, &store.failing(Fault::Refuses)),
        ImportError::Store(StorageError::Unavailable)
    ));
    assert!(matches!(
        Vault::open_with_key(dir.path(), &VAULT_KEY),
        Err(VaultError::ImportUnfinished)
    ));
    assert!(matches!(
        Vault::create_with_key(dir.path(), &VAULT_KEY),
        Err(VaultError::ImportUnfinished)
    ));

    assert!(alice.import(dir.path(), &store).is_ok());
}

#[test]
fn an_import_whose_last_write_landed_unseen_is_finished_by_running_it_again() {
    let alice = fixture().alice;
    let dir = tempfile::tempdir().unwrap();
    let store = alice.store();
    assert!(
        alice
            .import(dir.path(), &store.failing(Fault::LandsThenFails))
            .is_ok()
    );

    let dir = tempfile::tempdir().unwrap();
    let store = alice.store();
    let unseen = alice.import(dir.path(), &store.failing(Fault::LandsUnseen));
    assert!(matches!(unseen, Err(ImportError::Store(_))));
    assert!(
        !Vault::exists(dir.path()),
        "not usable before it is finished"
    );

    let finished = alice.import(dir.path(), &store).unwrap();

    assert_eq!(finished.contacts().len(), 1);
    drop(finished);
    assert!(Vault::exists(dir.path()));
}

#[test]
fn a_user_with_nothing_to_import_or_an_existing_vault_is_refused() {
    let alice = fixture().alice;
    let dir = tempfile::tempdir().unwrap();
    assert!(matches!(
        alice.import(dir.path(), &AppStore::holding(None)),
        Err(ImportError::NothingToImport)
    ));
    let store = alice.store();
    let before = store.held();
    drop(client(dir.path(), "Someone", "wss://relay.example/ws"));
    assert!(matches!(
        alice.import(dir.path(), &store),
        Err(ImportError::Client(ClientError::Vault(
            VaultError::AlreadyExists
        )))
    ));
    assert_eq!(store.held(), before);
    assert_eq!(reopen(dir.path()).name(), "Someone");
}

#[test]
fn an_import_registers_and_blocks_whoever_the_core_missed_and_carries_relays() {
    let alice = fixture().alice;
    let (dir, other) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let carol = client(other.path(), "Carol", "wss://c.relay.example/ws");
    let mut state = alice.imported();
    state.contacts.push(ImportedContact {
        card: carol.card().unwrap(),
        name: "Carol from work".into(),
        relays: vec!["wss://c.relay.example/ws".into(), "not a relay".into()],
        preferred_relay: Some("wss://c.relay.example/ws".into()),
        relationship: Relationship::Contact,
        verified_in_person: false,
        card_issued_at_ms: 0,
    });
    state.blocked.push(Blocked {
        member_id: "ab".repeat(48),
        name: "Trent".into(),
        account: None,
        devices: Vec::new(),
    });
    let now = now_ms();
    state.dropped_relays = vec![crate::directory::DroppedRelay {
        url: "wss://old.example/ws".into(),
        dropped_at_ms: now,
        awaiting: vec![],
        push_token: None,
    }];
    state.announce_relays = true;

    let client = Client::import(
        dir.path(),
        &VAULT_KEY,
        Arc::new(alice.keys()),
        &mut alice.store(),
        state,
    )
    .unwrap();

    let carol_here = client.resolve("Carol").unwrap();
    assert_eq!(carol_here.relays, ["wss://c.relay.example/ws"]);
    assert_eq!(
        carol_here.preferred_relay,
        Some(carol_here.relays[0].clone())
    );
    let mailboxes: Vec<_> = client
        .pending_deposits()
        .unwrap()
        .iter()
        .map(|deposit| deposit.recipient)
        .collect();
    assert!(mailboxes.contains(&carol.mailbox_address()), "a KeyPackage");
    assert!(client.is_draining("wss://old.example/ws"));
    assert!(client.is_blocked(&"ab".repeat(48)));
}

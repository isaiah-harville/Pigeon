// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! The SDK seam without a relay: what a host sees from each call.

use std::path::Path;
use std::sync::Arc;

use pigeon_client::wake::WakeDir;
use pigeon_core::{MemberId, SigningKeypair};
use pigeon_ffi::sdk::{
    drain_mailbox_to_spool, messaging_identity_exists, Attachment, MessagingClient,
    MessagingConfig, MessagingError, Relationship, SpoolDrain, TrustLevel, WakeDrain,
};
use tempfile::TempDir;

const RELAY: &str = "wss://relay.invalid/ws";

fn config(dir: &Path, passphrase: &str) -> MessagingConfig {
    MessagingConfig {
        storage_dir: dir.to_string_lossy().into_owned(),
        passphrase: passphrase.into(),
        relay_ca_file: None,
    }
}

fn create(home: &TempDir, name: &str) -> Arc<MessagingClient> {
    MessagingClient::create(
        config(&home.path().join(name), "a passphrase"),
        name.into(),
        vec![RELAY.into()],
    )
    .expect("create a client")
}

#[test]
fn an_in_person_swap_makes_verified_contacts_with_equal_safety_numbers() {
    let home = tempfile::tempdir().unwrap();
    let ada = create(&home, "Ada");
    let bob = create(&home, "Bob");

    let added = ada
        .add_contact(bob.card_qr_payload().unwrap(), true)
        .unwrap();
    bob.add_contact(ada.card_link().unwrap(), true).unwrap();

    assert_eq!(added.member_id, bob.member_id());
    assert_eq!(added.name, "Bob");
    assert_eq!(added.relays, vec![RELAY.to_owned()]);
    assert_eq!(added.relationship, Relationship::Contact);
    assert_eq!(added.trust, TrustLevel::VerifiedInPerson);
    assert_eq!(ada.contacts().unwrap(), vec![added]);
    assert_eq!(
        ada.safety_number(bob.member_id()).unwrap(),
        bob.safety_number(ada.member_id()).unwrap()
    );
    assert!(ada.next_event().unwrap().is_none());
}

#[test]
fn a_directory_vouched_contact_names_its_directory_until_verified() {
    let home = tempfile::tempdir().unwrap();
    let ada = create(&home, "Ada");
    let bob = create(&home, "Bob");

    let vouched = ada
        .add_vouched_contact(
            bob.card().unwrap(),
            "Example Accounts".into(),
            "bob-42".into(),
        )
        .unwrap();
    assert_eq!(
        vouched.trust,
        TrustLevel::DirectoryVouched {
            directory: "Example Accounts".into(),
            account: "bob-42".into()
        }
    );
    assert_eq!(vouched.relationship, Relationship::Contact);

    ada.mark_verified(bob.member_id()).unwrap();
    assert_eq!(
        ada.contacts().unwrap()[0].trust,
        TrustLevel::VerifiedInPerson
    );

    let refused = ada.add_vouched_contact(bob.card().unwrap(), "".into(), "bob-42".into());
    assert!(matches!(refused, Err(MessagingError::Invalid { .. })));
}

#[test]
fn a_link_contact_is_an_unverified_request_on_both_sides() {
    let home = tempfile::tempdir().unwrap();
    let ada = create(&home, "Ada");
    let bob = create(&home, "Bob");

    let added = ada.add_contact(bob.card_link().unwrap(), false).unwrap();

    assert_eq!(added.relationship, Relationship::OutgoingRequest);
    assert_eq!(added.trust, TrustLevel::Unverified);
    assert!(ada.send_text(bob.member_id(), "hello".into(), None).is_ok());
    assert!(
        bob.requests().unwrap().is_empty(),
        "nothing travelled without a relay"
    );
}

#[test]
fn reopening_needs_the_same_passphrase_and_one_client_per_directory() {
    let home = tempfile::tempdir().unwrap();
    let dir = home.path().join("Ada");
    assert!(!messaging_identity_exists(dir.to_string_lossy().into()));
    let ada = create(&home, "Ada");
    let member_id = ada.member_id();
    assert!(messaging_identity_exists(dir.to_string_lossy().into()));

    assert!(matches!(
        MessagingClient::open(config(&dir, "a passphrase")),
        Err(MessagingError::Busy)
    ));
    assert!(matches!(
        MessagingClient::create(config(&dir, "a passphrase"), "Ada".into(), vec![]),
        Err(MessagingError::AlreadyExists)
    ));
    drop(ada);

    assert!(matches!(
        MessagingClient::open(config(&dir, "not the passphrase")),
        Err(MessagingError::WrongPassphrase)
    ));
    let reopened = MessagingClient::open(config(&dir, "a passphrase")).unwrap();
    assert_eq!(reopened.member_id(), member_id);
    assert_eq!(reopened.name(), "Ada");
    assert_eq!(reopened.relays().unwrap(), vec![RELAY.to_owned()]);
    assert!(matches!(
        MessagingClient::open(config(&home.path().join("nobody"), "a passphrase")),
        Err(MessagingError::NotInitialized)
    ));
}

#[test]
fn a_vault_write_that_fails_is_returned_to_the_host() {
    let home = tempfile::tempdir().unwrap();
    let ada = create(&home, "Ada");
    let bob = create(&home, "Bob");
    ada.add_contact(bob.card_qr_payload().unwrap(), true)
        .unwrap();
    // A non-empty directory where the contact directory's next sealed
    // generation goes makes the atomic rename fail, even for root.
    let target = home.path().join("Ada").join("directory.sealed");
    std::fs::remove_file(&target).unwrap();
    std::fs::create_dir(&target).unwrap();
    std::fs::write(target.join("blocker"), b"").unwrap();

    let renamed = ada.rename_contact(bob.member_id(), "Robert".into());

    assert!(
        matches!(renamed, Err(MessagingError::Storage { .. })),
        "{renamed:?}"
    );
}

#[test]
fn unknown_ids_and_bad_input_are_named() {
    let home = tempfile::tempdir().unwrap();
    let ada = create(&home, "Ada");

    assert!(matches!(
        ada.send_text("00".into(), "hi".into(), None),
        Err(MessagingError::Unknown { .. })
    ));
    assert!(matches!(
        ada.group("ab".into()),
        Err(MessagingError::Unknown { .. })
    ));
    assert!(matches!(
        ada.join("https://example.com/not-an-invite".into()),
        Err(MessagingError::Invalid { .. })
    ));
    assert!(matches!(
        ada.add_contact("not a card".into(), true),
        Err(MessagingError::Invalid { .. })
    ));
    assert!(matches!(
        MessagingClient::create(
            config(&home.path().join("Bob"), "a passphrase"),
            "Bob".into(),
            vec!["http://relay.example".into()]
        ),
        Err(MessagingError::Invalid { .. })
    ));
    let missing_ca = MessagingConfig {
        relay_ca_file: Some(home.path().join("missing.pem").to_string_lossy().into()),
        ..config(&home.path().join("Cy"), "a passphrase")
    };
    assert!(matches!(
        MessagingClient::create(missing_ca, "Cy".into(), vec![]),
        Err(MessagingError::Invalid { .. })
    ));
}

#[test]
fn a_group_on_a_relay_that_is_not_wss_is_a_relay_error() {
    let home = tempfile::tempdir().unwrap();
    let ada = create(&home, "Ada");
    let created = pollster(ada.create_group("Birds".into(), vec![], "ws://localhost:1/ws".into()));
    assert!(
        matches!(created, Err(MessagingError::Relay { .. })),
        "{created:?}"
    );
}

#[test]
fn starting_and_stopping_twice_is_harmless() {
    let home = tempfile::tempdir().unwrap();
    let ada = create(&home, "Ada");
    ada.start().unwrap();
    ada.start().unwrap();
    assert!(ada.is_started());
    ada.stop();
    ada.stop();
    assert!(!ada.is_started());
}

#[test]
fn the_root_seed_is_the_key_whose_digest_is_the_member_id() {
    let home = tempfile::tempdir().unwrap();
    let ada = create(&home, "Ada");
    let seed: [u8; 32] = ada.root_seed().unwrap().try_into().unwrap();
    let key = SigningKeypair::from_seed(&seed);
    assert_eq!(
        hex::encode(MemberId::of(&key.public_key()).as_bytes()),
        ada.member_id()
    );
}

#[test]
fn a_drain_needs_a_32_byte_seed_and_the_wake_settings() {
    let home = tempfile::tempdir().unwrap();
    let wake = home.path().join("wake").to_string_lossy().into_owned();
    let short = drain_mailbox_to_spool(vec![1; 31], wake.clone(), 1_000);
    assert!(
        matches!(short, Err(MessagingError::Invalid { .. })),
        "{short:?}"
    );
    assert!(matches!(
        drain_mailbox_to_spool(vec![1; 32], wake, 1_000),
        Ok(None)
    ));
}

#[test]
fn a_drain_reports_a_relay_it_cannot_reach_and_spools_nothing() {
    let home = tempfile::tempdir().unwrap();
    let closed = "ws://127.0.0.1:1/ws".to_owned();
    let ada = MessagingClient::create(
        config(&home.path().join("Ada"), "a passphrase"),
        "Ada".into(),
        vec![closed.clone()],
    )
    .unwrap();
    let wake = home.path().join("wake").to_string_lossy().into_owned();
    ada.write_wake_settings(wake.clone()).unwrap();

    let drained = drain_mailbox_to_spool(ada.root_seed().unwrap(), wake.clone(), 2_000).unwrap();

    assert_eq!(
        drained,
        Some(WakeDrain {
            spooled: 0,
            unreachable: vec![closed],
        })
    );
    assert_eq!(
        ada.receive_spooled(wake).unwrap(),
        SpoolDrain {
            applied: 0,
            kept: 0
        }
    );
}

#[test]
fn the_push_token_is_checked_and_written_to_the_wake_settings() {
    let home = tempfile::tempdir().unwrap();
    let ada = create(&home, "Ada");
    let wake = home.path().join("wake");
    let refused = ada.set_push_token(Some("not hex".into()));
    assert!(
        matches!(refused, Err(MessagingError::Invalid { .. })),
        "{refused:?}"
    );

    ada.set_push_token(Some("a1b2c3".into())).unwrap();
    ada.write_wake_settings(wake.to_string_lossy().into_owned())
        .unwrap();

    let settings = WakeDir::new(wake).load().unwrap().unwrap();
    assert_eq!(settings.push_token.unwrap().as_str(), "a1b2c3");
    assert_eq!(settings.relays, vec![RELAY.to_owned()]);
}

#[test]
fn closing_frees_the_directory_and_ends_listeners_and_calls() {
    let home = tempfile::tempdir().unwrap();
    let ada = MessagingClient::create(
        config(&home.path().join("Ada"), "a passphrase"),
        "Ada".into(),
        vec!["ws://127.0.0.1:1/ws".into()],
    )
    .unwrap();
    ada.start().unwrap();
    let listener = ada.listen();
    let waiting = std::thread::spawn({
        let listener = listener.clone();
        move || pollster(async { while listener.next_update().await.is_some() {} })
    });
    let member_id = ada.member_id();

    pollster(async { ada.close() });

    waiting.join().unwrap();
    let reopened = MessagingClient::open(config(&home.path().join("Ada"), "a passphrase")).unwrap();
    assert_eq!(reopened.member_id(), member_id);
    assert_eq!(ada.member_id(), member_id);
    for closed in [
        ada.contacts().map(drop),
        ada.start(),
        ada.next_event().map(drop),
        ada.set_relays(vec![]),
    ] {
        assert!(matches!(closed, Err(MessagingError::Closed)), "{closed:?}");
    }
    assert!(pollster(ada.listen().next_update()).is_none());
    ada.close();
}

#[test]
fn a_cancelled_listener_ends_alone() {
    let home = tempfile::tempdir().unwrap();
    let ada = create(&home, "Ada");
    let (one, two) = (ada.listen(), ada.listen());
    one.cancel();
    assert!(pollster(one.next_update()).is_none());
    assert!(pollster(two.next_update()).is_some());
}

#[test]
fn an_attachment_on_a_relay_the_user_does_not_use_is_refused_before_connecting() {
    use prost::Message as _;
    let home = tempfile::tempdir().unwrap();
    let ada = create(&home, "Ada");
    let pointer = pigeon_core::wire_proto::AttachmentPointer {
        relay_url: "wss://tracker.example/ws".into(),
        chunk_locators: vec![vec![7; 32]],
        key: vec![9; 32],
        size: 10,
        media_type: "image/png".into(),
        ..Default::default()
    };
    let attachment = Attachment {
        media_type: "image/png".into(),
        file_name: None,
        size: 10,
        width: 0,
        height: 0,
        duration_ms: 0,
        thumbnail: vec![],
        pointer: pointer.encode_to_vec(),
    };
    let target = home.path().join("photo.png");
    let path = target.to_string_lossy().into_owned();

    let refused = pollster(ada.fetch_attachment(attachment.clone(), path.clone(), None));

    assert!(
        matches!(&refused, Err(MessagingError::Refused { message }) if message.contains("tracker.example")),
        "{refused:?}"
    );
    assert_eq!(
        std::fs::read_dir(home.path()).unwrap().count(),
        1,
        "only the vault"
    );
    ada.close();
    let closed = pollster(ada.fetch_attachment(attachment, path, None));
    assert!(matches!(closed, Err(MessagingError::Closed)), "{closed:?}");
}

/// Drives a future to completion on this thread, as a foreign executor would.
fn pollster<F: std::future::Future>(future: F) -> F::Output {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(future)
}

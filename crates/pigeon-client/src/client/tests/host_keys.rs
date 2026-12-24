// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Identity keys in a host's key store: what a lock takes away, what still
//! works, and that nothing is used up by a call the lock stopped.

use std::sync::atomic::{AtomicBool, Ordering};

use pigeon_core::{IdentityError, IdentityPurpose, SecureIdentity, SigningKeypair};

use super::*;
use crate::identity::HostKeys;
use crate::vault::VaultError;

pub(super) const VAULT_KEY: [u8; 32] = [0x5a; 32];
const RELAY: &str = "wss://a.relay.example/ws";

/// The app's key store: the root key is readable after the first unlock, the
/// others only while the device is unlocked.
pub(super) struct DeviceKeys {
    seed: u8,
    pub(super) locked: AtomicBool,
}

impl DeviceKeys {
    pub(super) fn new(seed: u8) -> Arc<Self> {
        Arc::new(Self {
            seed,
            locked: AtomicBool::new(false),
        })
    }

    pub(super) fn lock(&self, locked: bool) {
        self.locked.store(locked, Ordering::Relaxed);
    }

    fn key(&self, purpose: &IdentityPurpose) -> Result<SigningKeypair, IdentityError> {
        let label = match purpose {
            IdentityPurpose::Root | IdentityPurpose::Relay => {
                return Ok(SigningKeypair::from_seed(&[self.seed; 32]));
            }
            scoped => format!("{scoped:?}"),
        };
        if self.locked.load(Ordering::Relaxed) {
            return Err(IdentityError::Unavailable);
        }
        let seed = Sha256::digest([&[self.seed], label.as_bytes()].concat());
        Ok(SigningKeypair::from_seed(&seed.into()))
    }
}

impl SecureIdentity for DeviceKeys {
    fn ensure_public_key(
        &self,
        purpose: IdentityPurpose,
    ) -> Result<SigningPublicKey, IdentityError> {
        Ok(self.key(&purpose)?.public_key())
    }

    fn sign(&self, purpose: IdentityPurpose, message: &[u8]) -> Result<Signature, IdentityError> {
        Ok(self.key(&purpose)?.sign(message))
    }
}

pub(super) fn hosted(dir: &Path, keys: &Arc<DeviceKeys>, name: &str) -> Client {
    let vault = Vault::create_with_key(dir, &VAULT_KEY).unwrap();
    Client::create_with_host_keys(Arc::new(vault), keys.clone(), name, vec![RELAY.into()]).unwrap()
}

pub(super) fn try_open(dir: &Path, keys: HostKeys) -> Result<Client, ClientError> {
    Client::open_with_host_keys(Arc::new(Vault::open_with_key(dir, &VAULT_KEY)?), keys)
}

/// Ada, whose keys her device holds, and Bob with a passphrase vault.
pub(super) fn paired_with_host(
    a_dir: &Path,
    b_dir: &Path,
    keys: &Arc<DeviceKeys>,
) -> (Client, Client, Contact) {
    let mut ada = hosted(a_dir, keys, "Ada");
    let mut bob = client(b_dir, "Bob", "wss://b.relay.example/ws");
    ada.add_contact(&card::qr_payload(&bob.card().unwrap()), true)
        .unwrap();
    bob.add_contact(&card::qr_payload(&ada.card().unwrap()), true)
        .unwrap();
    settle(&mut ada, &mut bob);
    let to_bob = ada.resolve("Bob").unwrap();
    (ada, bob, to_bob)
}

#[test]
fn a_host_key_client_chats_with_a_passphrase_client_and_seals_no_seed() {
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let keys = DeviceKeys::new(7);
    let (mut ada, mut bob, to_bob) = paired_with_host(a.path(), b.path(), &keys);

    ada.send_text(&to_bob, "from the key store").unwrap();
    let received = settle(&mut ada, &mut bob);

    assert_eq!(
        received.iter().find_map(message),
        Some(("Ada", "from the key store", false))
    );
    assert!(matches!(ada.root_seed(), Err(ClientError::NotAllowed(_))));
    drop(ada);
    for label in ["identity.mldsa65", "identity.mls.mldsa65"] {
        assert!(!a.path().join(format!("{label}.sealed")).exists());
    }
    assert_eq!(try_open(a.path(), keys).unwrap().contacts().len(), 1);
}

#[test]
fn a_vault_opens_only_with_the_kind_of_key_and_the_identity_it_was_made_with() {
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let keys = DeviceKeys::new(7);
    drop(hosted(a.path(), &keys, "Ada"));
    drop(client(b.path(), "Bob", RELAY));
    let refusal = |result: Result<Client, ClientError>| match result {
        Err(ClientError::Vault(error)) => error,
        Err(other) => panic!("{other:?}"),
        Ok(_) => panic!("opened"),
    };

    assert!(matches!(
        refusal(try_open(a.path(), DeviceKeys::new(8))),
        VaultError::IdentityMismatch
    ));
    let sealed = Vault::open_with_key(a.path(), &VAULT_KEY).unwrap();
    assert!(matches!(
        refusal(Client::open(Arc::new(sealed))),
        VaultError::NeedsHostIdentity
    ));
    let wrong = Vault::open_with_key(a.path(), &[1; 32]).unwrap();
    assert!(matches!(
        refusal(Client::open_with_host_keys(Arc::new(wrong), keys.clone())),
        VaultError::Unseal
    ));
    assert!(matches!(
        Vault::open(a.path(), "pw"),
        Err(VaultError::WrongKeySource)
    ));
    assert!(matches!(
        Vault::open_with_key(b.path(), &VAULT_KEY),
        Err(VaultError::WrongKeySource)
    ));
    let passphrase = Vault::open(b.path(), "pw").unwrap();
    assert!(matches!(
        refusal(Client::open_with_host_keys(
            Arc::new(passphrase),
            keys.clone()
        )),
        VaultError::HoldsIdentity
    ));
    assert!(try_open(a.path(), keys).is_ok());
}

#[test]
fn a_message_sent_while_the_keys_are_locked_is_refused_and_sent_once_after_unlock() {
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let keys = DeviceKeys::new(7);
    let (mut ada, mut bob, to_bob) = paired_with_host(a.path(), b.path(), &keys);
    let id = new_uuid();
    keys.lock(true);

    let refused = ada
        .send_message(&to_bob, &"hello".into(), None, Some(&id))
        .unwrap_err();

    assert!(refused.needs_keys(), "{refused:?}");
    assert!(ada.pending_deposits().unwrap().is_empty());
    keys.lock(false);
    ada.send_message(&to_bob, &"hello".into(), None, Some(&id))
        .unwrap();
    let texts: Vec<_> = settle(&mut ada, &mut bob)
        .iter()
        .filter_map(message)
        .map(|(_, text, _)| text.to_owned())
        .collect();
    assert_eq!(texts, ["hello"]);
}

#[test]
fn a_message_that_arrives_while_locked_is_kept_and_acked_only_after_unlock() {
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let keys = DeviceKeys::new(7);
    let (mut ada, mut bob, _) = paired_with_host(a.path(), b.path(), &keys);
    keys.lock(true);
    let message_id = send_unread(&mut bob, &mut ada, "while you were away");

    let event = ada.next_event().unwrap().unwrap();
    let refused = ada.ack(&event.id).unwrap_err();

    assert!(refused.needs_keys(), "the receipt needs the MLS key");
    assert_eq!(ada.next_event().unwrap().unwrap().id, event.id);
    keys.lock(false);
    ada.ack(&event.id).unwrap();
    assert!(ada.next_event().unwrap().is_none());
    assert!(settle(&mut ada, &mut bob).contains(&EventBody::Delivered {
        to: crate::event::ContactRef {
            member_id: hex::encode(ada.member_id().as_bytes()),
            name: "Ada".into(),
            conversation_id: hex::encode(ada.member_id().as_bytes()),
        },
        message_id,
    }));
}

#[test]
fn an_envelope_that_needs_a_locked_key_stays_on_the_relay_and_in_the_spool() {
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let keys = DeviceKeys::new(7);
    let mut ada = hosted(a.path(), &keys, "Ada");
    let mut bob = client(b.path(), "Bob", "wss://b.relay.example/ws");
    bob.add_contact(&card::qr_payload(&ada.card().unwrap()), true)
        .unwrap();
    let key_package = decode(&bob.pending_deposits().unwrap()[0]);
    let spool_dir = tempfile::tempdir().unwrap();
    let spool = crate::spool::Spool::new(spool_dir.path().to_path_buf());
    spool.store(&key_package).unwrap();
    keys.lock(true);

    assert_eq!(ada.receive(&key_package).disposition(), Disposition::Retry);
    let applied = |applied, kept| SpoolApplied { applied, kept };
    assert_eq!(ada.receive_spool(&spool).unwrap(), applied(0, 1));
    keys.lock(false);
    assert!(ada.keys_available().unwrap(), "the relay still has it");
    assert!(!ada.keys_available().unwrap());
    assert_eq!(ada.receive_spool(&spool).unwrap(), applied(1, 0));
}

#[test]
fn a_contact_change_a_lock_stopped_is_finished_once_the_keys_are_back() {
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let keys = DeviceKeys::new(7);
    let mut ada = hosted(a.path(), &keys, "Ada");
    let mut bob = client(b.path(), "Bob", "wss://b.relay.example/ws");
    let to_ada = bob
        .add_contact(&card::qr_payload(&ada.card().unwrap()), false)
        .unwrap();
    bob.send_text(&to_ada, "may I?").unwrap();
    settle(&mut bob, &mut ada);
    let request = ada.requests().next().unwrap().clone();
    keys.lock(true);

    let refused = ada.accept_request(&request).unwrap_err();
    assert!(refused.needs_keys(), "{refused:?}");
    ada.keys_available().unwrap();
    drop(ada);
    let mut ada = try_open(a.path(), keys.clone()).expect("a locked key does not stop opening");
    keys.lock(false);
    ada.keys_available().unwrap();

    assert_eq!(ada.contacts()[0].relationship, Relationship::Contact);
    assert!(
        deliver(&mut ada, &mut bob)
            .iter()
            .any(|event| matches!(event, EventBody::Accepted { .. }))
    );
}

#[test]
fn a_relay_change_made_while_locked_is_announced_after_unlock() {
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let keys = DeviceKeys::new(7);
    let (mut ada, mut bob, _) = paired_with_host(a.path(), b.path(), &keys);
    let moved = vec!["wss://new.relay.example/ws".to_owned()];
    keys.lock(true);

    assert!(ada.set_relays(moved.clone()).unwrap_err().needs_keys());
    keys.lock(false);
    ada.set_relays(moved.clone()).unwrap();
    settle(&mut ada, &mut bob);

    assert_eq!(bob.resolve("Ada").unwrap().relays, moved);
}

#[test]
fn an_mls_key_that_changed_while_locked_is_never_used() {
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let keys = DeviceKeys::new(7);
    let (ada, _bob, to_bob) = paired_with_host(a.path(), b.path(), &keys);
    drop(ada);
    struct Replaced(Arc<DeviceKeys>, Arc<DeviceKeys>);
    impl SecureIdentity for Replaced {
        fn ensure_public_key(&self, p: IdentityPurpose) -> Result<SigningPublicKey, IdentityError> {
            let keys = if p == IdentityPurpose::Root {
                &self.0
            } else {
                &self.1
            };
            keys.ensure_public_key(p)
        }
        fn sign(&self, p: IdentityPurpose, message: &[u8]) -> Result<Signature, IdentityError> {
            self.1.sign(p, message)
        }
    }
    let other = DeviceKeys::new(9);
    let replaced = Arc::new(Replaced(keys, other.clone()));
    other.lock(true);
    let mut ada = try_open(a.path(), replaced.clone()).unwrap();
    other.lock(false);

    assert!(ada.send_text(&to_bob, "no").unwrap_err().needs_keys());
    drop(ada);
    assert!(matches!(
        try_open(a.path(), replaced),
        Err(ClientError::Vault(VaultError::IdentityMismatch))
    ));
}

#[test]
fn a_user_with_more_relays_than_a_card_holds_still_has_a_card_and_reads_them_all() {
    let dir = tempfile::tempdir().unwrap();
    let mut ada = client(dir.path(), "Ada", RELAY);
    let relays: Vec<_> = (0..6).map(|n| format!("wss://r{n}.example/ws")).collect();

    ada.set_relays(relays.clone()).unwrap();

    let card = card::verify(&ada.card().unwrap()).unwrap();
    assert_eq!(card.relay_urls, relays[..4]);
    assert!(relays.iter().all(|relay| ada.is_reading(relay)));
    drop(ada);
    assert_eq!(reopen(dir.path()).relays(), relays);
}

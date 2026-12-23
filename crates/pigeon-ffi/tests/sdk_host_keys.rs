// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Host-held keys and the app import across the SDK seam.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use pigeon_core::{ClientCommand, SigningKeypair, wire_proto};
use pigeon_ffi::sdk::{
    AppState, HostKeysConfig, ImportedContact, MessagingClient, MessagingError, Relationship,
    TrustLevel, erase_messaging_storage, messaging_identity_exists,
};
use pigeon_ffi::{
    Checkpoint, CheckpointStore, FfiClient, IdentityPurposeKind, IdentityPurposeRequest,
    PigeonError, PlatformError, PlatformIdentity,
};
use prost::Message;

const RELAY: &str = "wss://relay.invalid/ws";

/// The app's key store: only the root key is readable while locked.
#[derive(Debug)]
struct Device {
    seed: u8,
    locked: AtomicBool,
}

impl Device {
    fn new(seed: u8) -> Arc<Self> {
        Arc::new(Self {
            seed,
            locked: AtomicBool::new(false),
        })
    }

    fn key(&self, kind: IdentityPurposeKind) -> Result<SigningKeypair, PlatformError> {
        let offset = match kind {
            IdentityPurposeKind::Root | IdentityPurposeKind::Relay => {
                return Ok(SigningKeypair::from_seed(&[self.seed; 32]));
            }
            IdentityPurposeKind::Mls => 1,
            IdentityPurposeKind::GroupCapability => 2,
            IdentityPurposeKind::GroupRecovery => 3,
        };
        if self.locked.load(Ordering::Relaxed) {
            return Err(PlatformError::Unavailable);
        }
        Ok(SigningKeypair::from_seed(&[self.seed + offset; 32]))
    }
}

impl PlatformIdentity for Device {
    fn ensure_public_key(&self, purpose: IdentityPurposeRequest) -> Result<Vec<u8>, PlatformError> {
        Ok(self.key(purpose.kind)?.public_key().to_vec())
    }

    fn sign(
        &self,
        purpose: IdentityPurposeRequest,
        message: Vec<u8>,
    ) -> Result<Vec<u8>, PlatformError> {
        Ok(self.key(purpose.kind)?.sign(&message).to_vec())
    }
}

#[derive(Debug, Default)]
struct AppStore(Mutex<Option<Checkpoint>>);

impl CheckpointStore for AppStore {
    fn load(&self) -> Result<Option<Checkpoint>, PlatformError> {
        Ok(self.0.lock().unwrap().clone())
    }

    fn replace(&self, expected_generation: u64, next: Checkpoint) -> Result<(), PlatformError> {
        let mut held = self.0.lock().unwrap();
        if held.as_ref().map_or(0, |held| held.generation) != expected_generation {
            return Err(PlatformError::Conflict);
        }
        *held = Some(next);
        Ok(())
    }
}

fn config(dir: &Path, key: &[u8]) -> HostKeysConfig {
    HostKeysConfig {
        storage_dir: dir.to_string_lossy().into_owned(),
        vault_key: key.to_vec(),
        relay_ca_file: None,
    }
}

fn create(
    dir: &Path,
    device: Option<Arc<Device>>,
    name: &str,
) -> Result<Arc<MessagingClient>, MessagingError> {
    let identity = device.map(|device| device as Arc<dyn PlatformIdentity>);
    MessagingClient::create_with_host_keys(
        config(dir, &[5; 32]),
        identity,
        name.into(),
        vec![RELAY.into()],
    )
}

fn register(card: Vec<u8>) -> ClientCommand {
    ClientCommand::register_pairwise_contact_with_relationship(
        "add",
        card,
        RELAY,
        wire_proto::PairwiseRelationship::Contact,
    )
    .unwrap()
}

#[test]
fn a_vault_key_of_the_wrong_length_or_value_is_refused() {
    let home = tempfile::tempdir().unwrap();
    let short = MessagingClient::create_with_host_keys(
        config(home.path(), &[5; 31]),
        None,
        "Ada".into(),
        vec![],
    );
    assert!(matches!(short, Err(MessagingError::Invalid { .. })));
    let ada = create(home.path(), None, "Ada").unwrap();
    assert_eq!(ada.root_seed().unwrap().len(), 32);
    ada.close();

    let open = |key: &[u8]| MessagingClient::open_with_host_keys(config(home.path(), key), None);
    assert!(matches!(
        open(&[6; 32]),
        Err(MessagingError::WrongPassphrase)
    ));
    assert_eq!(open(&[5; 32]).unwrap().member_id(), ada.member_id());
}

#[test]
fn a_call_the_lock_stops_is_retryable_and_the_host_keeps_its_root_key() {
    let home = tempfile::tempdir().unwrap();
    let device = Device::new(10);
    let ada = create(&home.path().join("Ada"), Some(device.clone()), "Ada").unwrap();
    let bob = create(&home.path().join("Bob"), None, "Bob").unwrap();
    assert!(matches!(
        ada.root_seed(),
        Err(MessagingError::Refused { .. })
    ));
    device.locked.store(true, Ordering::Relaxed);

    let refused = ada.add_contact(bob.card_link().unwrap(), true);
    assert!(
        matches!(refused, Err(MessagingError::KeysUnavailable)),
        "{refused:?}"
    );
    ada.keys_available().unwrap();
    assert!(ada.contacts().unwrap().is_empty());
    device.locked.store(false, Ordering::Relaxed);
    ada.keys_available().unwrap();

    assert_eq!(ada.contacts().unwrap()[0].member_id, bob.member_id());
}

#[test]
fn another_identity_than_the_vaults_is_refused() {
    let home = tempfile::tempdir().unwrap();
    create(home.path(), Some(Device::new(10)), "Ada")
        .unwrap()
        .close();
    for identity in [Some(Device::new(20) as Arc<dyn PlatformIdentity>), None] {
        let refused = MessagingClient::open_with_host_keys(config(home.path(), &[5; 32]), identity);
        assert!(matches!(refused, Err(MessagingError::Refused { .. })));
    }
}

#[test]
fn importing_the_app_ends_its_own_client_for_good() {
    let home = tempfile::tempdir().unwrap();
    let device = Device::new(10);
    let store = Arc::new(AppStore::default());
    let bob = create(&home.path().join("Bob"), None, "Bob").unwrap();
    let app = FfiClient::new(device.clone(), store.clone()).unwrap();
    app.execute(register(bob.card().unwrap()).encode()).unwrap();
    let dir = home.path().join("Ada");
    let import = |dir: &Path| {
        let state = AppState {
            name: "Ada".into(),
            relays: vec![RELAY.into()],
            dropped_relays: vec![],
            former_relays: vec![],
            announce_relays: false,
            contacts: vec![ImportedContact {
                card: bob.card().unwrap(),
                name: "Bobby".into(),
                relays: vec![RELAY.into()],
                preferred_relay: None,
                relationship: Relationship::Contact,
                verified_in_person: true,
                card_issued_at_ms: 0,
            }],
            blocked: vec![],
        };
        MessagingClient::import_app(config(dir, &[5; 32]), device.clone(), store.clone(), state)
    };

    let ada = import(&dir).unwrap();

    let contact = &ada.contacts().unwrap()[0];
    assert_eq!(
        (contact.name.as_str(), &contact.trust),
        ("Bobby", &TrustLevel::VerifiedInPerson)
    );
    let again = ClientCommand::remove_pairwise_contact(
        "remove",
        pigeon_core::MemberId::from_bytes(&hex::decode(bob.member_id()).unwrap()).unwrap(),
    )
    .unwrap();
    assert!(matches!(
        app.execute(again.encode()),
        Err(PigeonError::Persistence)
    ));
    assert!(matches!(
        FfiClient::new(device.clone(), store.clone()),
        Err(PigeonError::UnsupportedVersion)
    ));
    assert!(matches!(import(&dir), Err(MessagingError::AlreadyExists)));
    assert!(matches!(
        import(&home.path().join("elsewhere")),
        Err(MessagingError::Refused { .. })
    ));
    let retired = store.load().unwrap().unwrap();
    let state = wire_proto::ClientCheckpoint::decode(retired.bytes.as_slice()).unwrap();
    assert!(state.openmls_checkpoint.is_empty(), "no MLS keys are left");
}

#[test]
fn erasing_storage_starts_the_user_over_under_a_new_key() {
    let home = tempfile::tempdir().unwrap();
    let dir = home.path().to_string_lossy().into_owned();
    let ada = create(home.path(), Some(Device::new(10)), "Ada").unwrap();
    assert!(matches!(
        erase_messaging_storage(dir.clone()),
        Err(MessagingError::Busy)
    ));
    ada.close();

    erase_messaging_storage(dir.clone()).unwrap();
    erase_messaging_storage(dir.clone()).unwrap();

    assert!(!messaging_identity_exists(dir));
    let fresh = create(home.path(), Some(Device::new(20)), "Ada").unwrap();
    assert_ne!(fresh.member_id(), ada.member_id());
}

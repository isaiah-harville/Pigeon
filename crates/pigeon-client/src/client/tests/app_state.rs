// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! What the iOS app keeps, for the import tests. `app_state.json` is the state
//! two real app sessions held after chatting.

use std::cell::Cell;
use std::collections::HashMap;
use std::sync::Mutex;

use base64::engine::general_purpose::STANDARD;
use pigeon_core::{
    IdentityError, IdentityPurpose, SealedCheckpoint, SecureIdentity, SigningKeypair, StorageError,
    WholeStateStore,
};
use serde::Deserialize;

use super::*;
use crate::client::import::{ImportError, ImportedContact, ImportedState};
use crate::directory::Blocked;

pub(super) const VAULT_KEY: [u8; 32] = [0x5a; 32];

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Fixture {
    pub(super) alice: Person,
    pub(super) bob: Person,
    pub(super) waiting_text: String,
}

#[derive(Clone, Deserialize)]
pub(super) struct Person {
    pub(super) state: State,
    pub(super) relays: Vec<String>,
    pub(super) seeds: HashMap<String, String>,
    generation: u64,
    checkpoint: String,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct State {
    pub(super) my_name: String,
    pub(super) contacts: Vec<AppContact>,
    pub(super) blocked_contacts: Vec<AppBlocked>,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct AppContact {
    name: String,
    pub(super) contact_card: String,
    #[serde(rename = "relayURLs")]
    pub(super) relays: Vec<String>,
    verified_in_person: bool,
    request_state: String,
    card_issued_at: u64,
}

#[derive(Clone, Deserialize)]
pub(super) struct AppBlocked {
    id: String,
    name: String,
}

pub(super) fn bytes(base64: &str) -> Vec<u8> {
    STANDARD.decode(base64).unwrap()
}

pub(super) fn fixture() -> Fixture {
    serde_json::from_str(include_str!("app_state.json")).unwrap()
}

impl Person {
    pub(super) fn keys(&self) -> Keychain {
        let seeds = self.seeds.iter();
        Keychain(
            seeds
                .map(|(account, seed)| (account.clone(), bytes(seed).try_into().unwrap()))
                .collect(),
        )
    }

    pub(super) fn checkpoint(&self) -> SealedCheckpoint {
        let bytes = bytes(&self.checkpoint);
        SealedCheckpoint {
            generation: self.generation,
            sha256: Sha256::digest(&bytes).into(),
            bytes,
        }
    }

    pub(super) fn store(&self) -> AppStore {
        AppStore::holding(Some(self.checkpoint()))
    }

    pub(super) fn imported(&self) -> ImportedState {
        ImportedState {
            name: self.state.my_name.clone(),
            relays: self.relays.clone(),
            contacts: self
                .state
                .contacts
                .iter()
                .map(|contact| ImportedContact {
                    card: bytes(&contact.contact_card),
                    name: contact.name.clone(),
                    relays: contact.relays.clone(),
                    preferred_relay: None,
                    relationship: match contact.request_state.as_str() {
                        "incoming" => Relationship::IncomingRequest,
                        "outgoing" => Relationship::OutgoingRequest,
                        _ => Relationship::Contact,
                    },
                    verified_in_person: contact.verified_in_person,
                    card_issued_at_ms: contact.card_issued_at,
                })
                .collect(),
            blocked: self
                .state
                .blocked_contacts
                .iter()
                .map(|blocked| Blocked {
                    member_id: hex::encode(bytes(&blocked.id)),
                    name: blocked.name.clone(),
                    account: None,
                    devices: Vec::new(),
                })
                .collect(),
            ..ImportedState::default()
        }
    }

    pub(super) fn import(&self, dir: &Path, store: &AppStore) -> Result<Client, ImportError> {
        Client::import(
            dir,
            &VAULT_KEY,
            Arc::new(self.keys()),
            &mut store.clone(),
            self.imported(),
        )
    }
}

/// The app's Keychain items by account, as `CoreIdentityProvider` names them.
#[derive(Clone)]
pub(super) struct Keychain(HashMap<String, [u8; 32]>);

impl Keychain {
    pub(super) fn key(&self, purpose: &IdentityPurpose) -> Result<SigningKeypair, IdentityError> {
        let group = |id: &[u8; 32], suffix| {
            format!("identity.group.{}.{suffix}.mldsa65.seed", hex::encode(id))
        };
        let account = match purpose {
            IdentityPurpose::Root | IdentityPurpose::Relay => "identity.root.mldsa65.seed".into(),
            IdentityPurpose::Mls => "identity.mls.mldsa65.seed".into(),
            IdentityPurpose::GroupCapability(id) => group(id, "capability"),
            IdentityPurpose::GroupRecovery(id) => group(id, "recovery"),
        };
        let seed = self.0.get(&account).ok_or(IdentityError::Unavailable)?;
        Ok(SigningKeypair::from_seed(seed))
    }
}

impl SecureIdentity for Keychain {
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

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Fault {
    None,
    /// The write fails and changes nothing.
    Refuses,
    /// The write lands, and the store reports a failure all the same.
    LandsThenFails,
    /// As `LandsThenFails`, and the store cannot be read back either.
    LandsUnseen,
}

/// The app's checkpoint store, shared by the old code and the import.
#[derive(Clone)]
pub(super) struct AppStore {
    held: Arc<Mutex<Option<SealedCheckpoint>>>,
    fault: Cell<Fault>,
    blind: Cell<bool>,
}

impl AppStore {
    pub(super) fn holding(checkpoint: Option<SealedCheckpoint>) -> Self {
        Self {
            held: Arc::new(Mutex::new(checkpoint)),
            fault: Cell::new(Fault::None),
            blind: Cell::new(false),
        }
    }

    pub(super) fn failing(&self, fault: Fault) -> Self {
        let store = self.clone();
        store.fault.set(fault);
        store
    }

    pub(super) fn held(&self) -> Option<SealedCheckpoint> {
        self.held.lock().unwrap().clone()
    }
}

impl WholeStateStore for AppStore {
    fn load(&self) -> Result<Option<SealedCheckpoint>, StorageError> {
        if self.blind.get() {
            return Err(StorageError::Unavailable);
        }
        Ok(self.held())
    }

    fn replace(&mut self, expected: u64, next: SealedCheckpoint) -> Result<(), StorageError> {
        let mut held = self.held.lock().unwrap();
        if held.as_ref().map_or(0, |held| held.generation) != expected {
            return Err(StorageError::Conflict);
        }
        if self.fault.get() == Fault::Refuses {
            return Err(StorageError::Unavailable);
        }
        *held = Some(next);
        match self.fault.get() {
            Fault::None => Ok(()),
            fault => {
                self.blind.set(fault == Fault::LandsUnseen);
                Err(StorageError::Unavailable)
            }
        }
    }
}

pub(super) type AppCore<S> = PigeonClient<S, Keychain>;

pub(super) fn send_from_app<S: WholeStateStore>(
    core: &mut AppCore<S>,
    to: MemberId,
    text: &str,
) -> Result<Vec<u8>, pigeon_core::Error> {
    let command = ClientCommand::send_direct_text(new_uuid(), to, text, "", 1)?;
    let sent = core.execute(command)?;
    let item = proto::OutboundItem::decode(sent.outbound[0].encode().as_slice()).unwrap();
    Ok(item.payload)
}

/// `payload` as the app deposits it on a relay.
pub(super) fn frame(to: &Client, payload: Vec<u8>) -> Vec<u8> {
    let envelope = pigeon_mesh::SessionEnvelope::anonymous(
        pigeon_mesh::EnvelopeType::Pairwise,
        to.mailbox_address().to_vec(),
        payload,
    );
    pigeon_mesh::MeshPacket::for_relay(envelope.encode()).encode()
}

pub(super) fn bob_mailbox(bob: &Person) -> [u8; 32] {
    let root = bob.keys().key(&IdentityPurpose::Root).unwrap();
    pigeon_core::mailbox_address(&root.public_key())
}

pub(super) fn text_of(event: &pigeon_core::AppEvent) -> Option<String> {
    let event = proto::AppEvent::decode(event.encode().as_slice()).unwrap();
    let proto::app_event::Body::DirectApplicationReceived(received) = event.body? else {
        return None;
    };
    match received.application?.body? {
        proto::direct_application::Body::Message(message) => Some(message.text),
        _ => None,
    }
}

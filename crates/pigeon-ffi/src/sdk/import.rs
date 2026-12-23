// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Moving an app that ran the messaging core itself onto the SDK.

use std::path::Path;
use std::sync::Arc;

use pigeon_client::client::Client;
use pigeon_client::client::import;
use pigeon_client::directory;

use super::host_keys::{host_keys, vault_key};
use super::{
    HostKeysConfig, MessagingClient, MessagingError, Relationship, exclude_from_backup, relay_tls,
};
use crate::client::ForeignStore;
use crate::{CheckpointStore, PlatformIdentity};

/// What the app keeps beside its keys and its core checkpoint. Message
/// history stays with the app.
#[derive(uniffi::Record)]
pub struct AppState {
    pub name: String,
    /// Every relay the user reads, in order. Contacts are told the first four.
    pub relays: Vec<String>,
    pub dropped_relays: Vec<ImportedDroppedRelay>,
    pub former_relays: Vec<ImportedFormerRelay>,
    /// Whether contacts have yet to be told about the latest relay change.
    pub announce_relays: bool,
    pub contacts: Vec<ImportedContact>,
    pub blocked: Vec<ImportedBlock>,
}

/// A relay the user stopped advertising and still reads.
#[derive(uniffi::Record)]
pub struct ImportedDroppedRelay {
    pub url: String,
    pub dropped_at_ms: i64,
    /// Message ids of the card updates no delivery receipt has come for.
    pub awaiting: Vec<String>,
}

/// A relay the user no longer reads that may still hold attachments for them.
#[derive(uniffi::Record)]
pub struct ImportedFormerRelay {
    pub url: String,
    pub left_at_ms: i64,
}

#[derive(uniffi::Record)]
pub struct ImportedContact {
    /// The contact's encoded card.
    pub card: Vec<u8>,
    /// What this user calls them.
    pub name: String,
    pub relays: Vec<String>,
    /// The one of `relays` the user chose to send to first.
    #[uniffi(default = None)]
    pub preferred_relay: Option<String>,
    /// Counts only for a contact the checkpoint does not hold.
    pub relationship: Relationship,
    pub verified_in_person: bool,
    /// `issued_at_ms` of the newest card update applied, or 0.
    pub card_issued_at_ms: u64,
}

#[derive(uniffi::Record)]
pub struct ImportedBlock {
    /// Hex of the member id.
    pub member_id: String,
    pub name: String,
}

#[uniffi::export]
impl MessagingClient {
    /// Moves an app's identity, chats, and contacts into a new vault, and
    /// returns the client that owns them from now on. `identity` is the key
    /// store the app's own core client used, and `checkpoints` its store,
    /// which must check the expected generation in `replace`. Drop that core
    /// client first, and let it hand over its pending events before that.
    ///
    /// The import completes or leaves the app's state as it was. Its last
    /// step replaces the app's checkpoint with one no core client opens, so
    /// the old code can never run beside the SDK. After a crash or an error,
    /// call it again with the same arguments while
    /// `messaging_identity_exists` returns false. It refuses a directory that
    /// holds a vault, and a checkpoint that was imported before.
    #[uniffi::constructor]
    pub fn import_app(
        config: HostKeysConfig,
        identity: Arc<dyn PlatformIdentity>,
        checkpoints: Arc<dyn CheckpointStore>,
        state: AppState,
    ) -> Result<Arc<Self>, MessagingError> {
        let key = vault_key(config.vault_key)?;
        let tls = relay_tls(config.relay_ca_file.as_deref())?;
        let storage = Path::new(&config.storage_dir);
        std::fs::create_dir_all(storage).map_err(|error| MessagingError::Storage {
            message: error.to_string(),
        })?;
        exclude_from_backup(storage)?;
        let client = Client::import(
            storage,
            &key,
            host_keys(identity),
            &mut ForeignStore {
                platform: checkpoints,
            },
            state.into(),
        )?;
        Ok(Self::assemble(client, tls, config.relay_ca_file))
    }
}

impl From<AppState> for import::ImportedState {
    fn from(state: AppState) -> Self {
        Self {
            name: state.name,
            relays: state.relays,
            dropped_relays: state
                .dropped_relays
                .into_iter()
                .map(|relay| directory::DroppedRelay {
                    url: relay.url,
                    dropped_at_ms: relay.dropped_at_ms,
                    awaiting: relay.awaiting,
                    push_token: None,
                })
                .collect(),
            former_relays: state
                .former_relays
                .into_iter()
                .map(|relay| directory::KnownRelay {
                    url: relay.url,
                    left_at_ms: Some(relay.left_at_ms),
                })
                .collect(),
            announce_relays: state.announce_relays,
            contacts: state.contacts.into_iter().map(Into::into).collect(),
            blocked: state
                .blocked
                .into_iter()
                .map(|blocked| directory::Blocked {
                    member_id: blocked.member_id,
                    name: blocked.name,
                    account: None,
                    devices: Vec::new(),
                })
                .collect(),
        }
    }
}

impl From<ImportedContact> for import::ImportedContact {
    fn from(contact: ImportedContact) -> Self {
        Self {
            card: contact.card,
            name: contact.name,
            relays: contact.relays,
            preferred_relay: contact.preferred_relay,
            relationship: match contact.relationship {
                Relationship::Contact => directory::Relationship::Contact,
                Relationship::OutgoingRequest => directory::Relationship::OutgoingRequest,
                Relationship::IncomingRequest => directory::Relationship::IncomingRequest,
            },
            verified_in_person: contact.verified_in_person,
            card_issued_at_ms: contact.card_issued_at_ms,
        }
    }
}

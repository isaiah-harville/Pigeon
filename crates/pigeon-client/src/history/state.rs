// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! This device's own bookkeeping for history, sealed in one row.

use prost::Message;
use zeroize::{Zeroize, Zeroizing};

use super::fact::Conversation;
use super::key::{HistoryKey, HistoryKeyId};
use super::recovery::RecoveryState;

/// The newest set of facts this version understands. Raising it makes every
/// device read its store again from the start, for the facts it skipped.
pub(super) const FACTS_VERSION: u32 = 1;

#[derive(Clone, Default)]
pub(super) struct State {
    /// The [`FACTS_VERSION`] that read the store up to `cursor`.
    pub(super) facts_version: u32,
    pub(super) cursor: Option<Vec<u8>>,
    /// Keys that sealed entries this device could not open yet.
    pub(super) waiting: Vec<HistoryKeyId>,
    /// Keys this device has written with or seen, and when each was made.
    pub(super) known_keys: Vec<(HistoryKeyId, i64)>,
    /// Known keys the key store no longer has, such as after the person reset
    /// it. What they sealed was sent again under another key.
    pub(super) lost_keys: Vec<HistoryKeyId>,
    /// Keys a deletion of all history retired.
    pub(super) dead_keys: Vec<HistoryKeyId>,
    /// The key that replaces every other once the store is emptied.
    pub(super) wipe: Option<HistoryKey>,
    pub(super) deleted_up_to_ms: Option<i64>,
    /// The time of the last deletion of everything. It holds for what another
    /// device hands over, whatever store this device uses since.
    pub(super) takes_after_ms: Option<i64>,
    pub(super) ephemeral: Vec<Conversation>,
    /// Whether a store was ever used, so entries may have to be removed there.
    pub(super) store_used: bool,
    /// [`HistoryStore::owner`](super::HistoryStore::owner) of the store that
    /// was last used.
    pub(super) owner: Option<Vec<u8>>,
    /// Whether to read the store from the start once it was read to the end.
    pub(super) read_again: bool,
    pub(super) recovery: RecoveryState,
}

#[derive(Clone, PartialEq, Message)]
struct WireState {
    #[prost(uint32, tag = "1")]
    facts_version: u32,
    #[prost(bytes = "vec", optional, tag = "2")]
    cursor: Option<Vec<u8>>,
    #[prost(bytes = "vec", repeated, tag = "3")]
    waiting: Vec<Vec<u8>>,
    #[prost(message, repeated, tag = "4")]
    known_keys: Vec<KnownKey>,
    #[prost(bytes = "vec", repeated, tag = "5")]
    dead_keys: Vec<Vec<u8>>,
    #[prost(bytes = "vec", optional, tag = "6")]
    wipe: Option<Vec<u8>>,
    #[prost(int64, optional, tag = "7")]
    deleted_up_to_ms: Option<i64>,
    #[prost(bytes = "vec", repeated, tag = "8")]
    ephemeral: Vec<Vec<u8>>,
    #[prost(bool, tag = "9")]
    store_used: bool,
    #[prost(bytes = "vec", optional, tag = "10")]
    owner: Option<Vec<u8>>,
    #[prost(bytes = "vec", repeated, tag = "11")]
    lost_keys: Vec<Vec<u8>>,
    #[prost(bool, tag = "12")]
    read_again: bool,
    #[prost(bytes = "vec", tag = "13")]
    recovery: Vec<u8>,
    #[prost(int64, optional, tag = "14")]
    takes_after_ms: Option<i64>,
}

#[derive(Clone, PartialEq, Message)]
struct KnownKey {
    #[prost(bytes = "vec", tag = "1")]
    id: Vec<u8>,
    #[prost(int64, tag = "2")]
    created_at_ms: i64,
}

impl State {
    pub(super) fn newest_key_ms(&self) -> Option<i64> {
        self.known_keys.iter().map(|(_, created)| *created).max()
    }

    pub(super) fn knows(&self, key: HistoryKeyId) -> bool {
        self.known_keys.iter().any(|(known, _)| *known == key)
    }

    pub(super) fn encode(&self) -> Zeroizing<Vec<u8>> {
        let ids = |ids: &[HistoryKeyId]| ids.iter().map(|id| id.0.to_vec()).collect();
        let mut wire = WireState {
            facts_version: self.facts_version,
            cursor: self.cursor.clone(),
            waiting: ids(&self.waiting),
            known_keys: self
                .known_keys
                .iter()
                .map(|(id, created_at_ms)| KnownKey {
                    id: id.0.to_vec(),
                    created_at_ms: *created_at_ms,
                })
                .collect(),
            lost_keys: ids(&self.lost_keys),
            dead_keys: ids(&self.dead_keys),
            wipe: self.wipe.as_ref().map(|key| key.to_secret_bytes().to_vec()),
            deleted_up_to_ms: self.deleted_up_to_ms,
            ephemeral: self.ephemeral.iter().map(|chat| chat.to_bytes()).collect(),
            store_used: self.store_used,
            owner: self.owner.clone(),
            read_again: self.read_again,
            recovery: self.recovery.encode(),
            takes_after_ms: self.takes_after_ms,
        };
        let bytes = Zeroizing::new(wire.encode_to_vec());
        wire.wipe.zeroize();
        wire.recovery.zeroize();
        bytes
    }

    pub(super) fn decode(bytes: &[u8]) -> Option<Self> {
        let mut wire = WireState::decode(bytes).ok()?;
        let recovery = Zeroizing::new(std::mem::take(&mut wire.recovery));
        let wipe = wire.wipe.take().map(Zeroizing::new);
        let id = |bytes: Vec<u8>| bytes.try_into().ok().map(HistoryKeyId);
        let ids = |all: Vec<Vec<u8>>| all.into_iter().map(id).collect::<Option<Vec<_>>>();
        Some(Self {
            facts_version: wire.facts_version,
            cursor: wire.cursor,
            waiting: ids(wire.waiting)?,
            known_keys: wire
                .known_keys
                .into_iter()
                .map(|key| Some((id(key.id)?, key.created_at_ms)))
                .collect::<Option<_>>()?,
            lost_keys: ids(wire.lost_keys)?,
            dead_keys: ids(wire.dead_keys)?,
            wipe: match wipe {
                Some(bytes) => Some(HistoryKey::from_secret_bytes(&bytes)?),
                None => None,
            },
            deleted_up_to_ms: wire.deleted_up_to_ms,
            takes_after_ms: wire.takes_after_ms.or(wire.deleted_up_to_ms),
            ephemeral: wire
                .ephemeral
                .iter()
                .map(|chat| Conversation::from_bytes(chat))
                .collect::<Option<_>>()?,
            store_used: wire.store_used,
            owner: wire.owner,
            read_again: wire.read_again,
            recovery: RecoveryState::decode(&recovery)?,
        })
    }
}

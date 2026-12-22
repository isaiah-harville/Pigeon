// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! The client's MLS state, kept apart by the chat or group it belongs to, so a
//! transaction decodes and encodes only what it touches.

use std::collections::{BTreeMap, HashSet};

use openmls::prelude::GroupId;

use super::openmls::{
    Cursor, KEY_PACKAGE_LABEL, TransactionalOpenMlsStorage, read_entry_count, write_entries,
};
use crate::Error;
use crate::wire::proto;

/// Labels of the entries OpenMLS stores under something other than a group.
const UNGROUPED_LABELS: [&[u8]; 3] = [b"EncryptionKeyPair", b"Psk", b"SignatureKeyPair"];

/// Whose state an entry is. The first byte of an owner says which kind it is.
const SHARED: u8 = b's';
const GROUP: u8 = b'g';
const KEY_PACKAGE: u8 = b'k';

pub(crate) fn group_owner(group_id: &[u8]) -> Vec<u8> {
    [&[GROUP], group_id].concat()
}

/// The state a transaction needs. Reading or writing a chat that is not in it
/// fails, so a scope that is too small cannot lose state.
pub(crate) struct MlsScope {
    groups: Option<HashSet<Vec<u8>>>,
    key_packages: bool,
}

impl MlsScope {
    pub(crate) fn everything() -> Self {
        Self {
            groups: None,
            key_packages: true,
        }
    }

    pub(crate) fn group(id: &[u8]) -> Self {
        Self::groups([id])
    }

    /// The groups with these ids. Issuing a KeyPackage needs no more.
    pub(crate) fn groups<'a>(ids: impl IntoIterator<Item = &'a [u8]>) -> Self {
        Self {
            groups: Some(ids.into_iter().map(group_owner).collect()),
            key_packages: false,
        }
    }

    /// Adds every unused KeyPackage, to find, delete, or consume one.
    pub(crate) fn and_key_packages(self) -> Self {
        Self {
            key_packages: true,
            ..self
        }
    }

    fn holds(&self, owner: &[u8]) -> bool {
        match owner.first() {
            Some(&GROUP) => self
                .groups
                .as_ref()
                .is_none_or(|groups| groups.contains(owner)),
            Some(&KEY_PACKAGE) => self.key_packages,
            _ => true,
        }
    }
}

impl TransactionalOpenMlsStorage {
    pub(crate) fn open(states: &[proto::StoredMlsState], scope: MlsScope) -> Result<Self, Error> {
        let mut storage = Self::new();
        for state in states.iter().filter(|state| scope.holds(&state.owner)) {
            storage.import(&state.entries)?;
        }
        storage.lacks_key_packages = !scope.key_packages;
        Ok(storage)
    }

    /// Writes what changed back to the `states` this storage was opened from.
    pub(crate) fn save(&self, states: &mut Vec<proto::StoredMlsState>) -> Result<(), Error> {
        let before = self.imported_owners();
        let after = self.encode_by_owner()?;
        for owner in before.iter().filter(|owner| !after.contains_key(*owner)) {
            if let Ok(at) = position(states, owner) {
                states.remove(at);
            }
        }
        for (owner, entries) in after {
            match position(states, &owner) {
                Ok(at) if before.contains(&owner) => {
                    if states[at].entries != entries {
                        states[at].entries = entries.into();
                    }
                }
                Ok(_) => return Err(Error::Serialization),
                Err(at) => states.insert(
                    at,
                    proto::StoredMlsState {
                        owner,
                        entries: entries.into(),
                    },
                ),
            }
        }
        Ok(())
    }
}

pub(crate) fn holds_group(states: &[proto::StoredMlsState], group_id: &[u8]) -> bool {
    position(states, &group_owner(group_id)).is_ok()
}

fn position(states: &[proto::StoredMlsState], owner: &[u8]) -> Result<usize, usize> {
    states.binary_search_by(|state| state.owner.as_slice().cmp(owner))
}

/// Takes apart the one checkpoint a whole store keeps.
pub(crate) fn split(checkpoint: &[u8]) -> Result<Vec<proto::StoredMlsState>, Error> {
    if checkpoint.is_empty() {
        return Ok(Vec::new());
    }
    by_owner(entries(checkpoint)?)
        .into_iter()
        .map(|(owner, entries)| {
            Ok(proto::StoredMlsState {
                owner,
                entries: write_entries(entries)?.into(),
            })
        })
        .collect()
}

/// The one checkpoint a whole store keeps, in the format it has always had.
pub(crate) fn merge(states: &[proto::StoredMlsState]) -> Result<Vec<u8>, Error> {
    if states.is_empty() {
        return Ok(Vec::new());
    }
    let mut all = Vec::new();
    for state in states {
        all.append(&mut entries(&state.entries)?);
    }
    write_entries(all)
}

/// Whether `states` are what this client writes: in order, each one's entries
/// its own.
pub(crate) fn are_well_formed(states: &[proto::StoredMlsState]) -> bool {
    states.is_sorted_by(|left, right| left.owner < right.owner)
        && states.iter().all(|state| {
            entries(&state.entries).is_ok_and(|entries| {
                !entries.is_empty() && entries.iter().all(|(key, _)| owner_of(key) == state.owner)
            })
        })
}

type Entry<'a> = (&'a [u8], &'a [u8]);

fn entries(checkpoint: &[u8]) -> Result<Vec<Entry<'_>>, Error> {
    let mut cursor = Cursor::new(checkpoint);
    let count = read_entry_count(&mut cursor)?;
    let entries = (0..count)
        .map(|_| Ok((cursor.read_bytes()?, cursor.read_bytes()?)))
        .collect::<Result<Vec<_>, Error>>()?;
    if !cursor.is_finished() {
        return Err(Error::Serialization);
    }
    Ok(entries)
}

pub(super) fn by_owner<'a, T>(
    entries: impl IntoIterator<Item = (&'a [u8], T)>,
) -> BTreeMap<Vec<u8>, Vec<(&'a [u8], T)>> {
    let mut owners: BTreeMap<_, Vec<_>> = BTreeMap::new();
    for (key, value) in entries {
        owners.entry(owner_of(key)).or_default().push((key, value));
    }
    owners
}

/// Whose state the entry under `key` is. OpenMLS's memory storage starts a key
/// with its label, then the JSON of what it is about: a group id, or a list
/// that starts with one. An entry this does not recognize is shared, and so in
/// every transaction.
pub(super) fn owner_of(key: &[u8]) -> Vec<u8> {
    let label_end = key
        .iter()
        .position(|byte| !byte.is_ascii_alphabetic())
        .unwrap_or(key.len());
    let (label, about) = key.split_at(label_end);
    if label == KEY_PACKAGE_LABEL {
        return [&[KEY_PACKAGE], key].concat();
    }
    if UNGROUPED_LABELS.contains(&label) {
        return vec![SHARED];
    }
    group_id(about).map_or_else(|| vec![SHARED], |id| group_owner(id.as_slice()))
}

fn group_id(about: &[u8]) -> Option<GroupId> {
    let about = serde_json::Deserializer::from_slice(about)
        .into_iter::<serde_json::Value>()
        .next()?
        .ok()?;
    let id = match about {
        serde_json::Value::Array(list) => list.into_iter().next()?,
        id => id,
    };
    serde_json::from_value(id).ok()
}

#[cfg(test)]
mod tests {
    use openmls_traits::OpenMlsProvider;

    use super::*;
    use crate::group::GroupId as PigeonGroupId;
    use crate::pairwise;
    use crate::pairwise::tests::Keys;

    /// Alice's state with a chat with Bob and a KeyPackage for Carol.
    fn alice_with_a_chat() -> (Keys, PigeonGroupId, Vec<proto::StoredMlsState>) {
        let (alice, bob, carol) = (Keys::new(1), Keys::new(2), Keys::new(3));
        let mut states = Vec::new();
        let issued =
            pairwise::issue_key_package(&bob, &TransactionalOpenMlsStorage::new(), alice.member())
                .unwrap();
        let bob_package =
            pairwise::PeerKeyPackage::parse(&issued.tls_bytes, alice.member()).unwrap();
        let storage = TransactionalOpenMlsStorage::open(&states, MlsScope::groups([])).unwrap();
        let (chat, _) = pairwise::create(&alice, &storage, &bob_package).unwrap();
        pairwise::issue_key_package(&alice, &storage, carol.member()).unwrap();
        storage.save(&mut states).unwrap();
        (alice, chat, states)
    }

    #[test]
    fn a_chat_and_a_key_package_are_kept_apart_and_merge_into_one_checkpoint() {
        let (_, chat, states) = alice_with_a_chat();

        let kinds: Vec<_> = states.iter().map(|state| state.owner[0]).collect();
        assert_eq!(kinds, [GROUP, KEY_PACKAGE]);
        assert!(holds_group(&states, chat.as_bytes()));
        assert!(are_well_formed(&states));
        let whole = merge(&states).unwrap();
        assert_eq!(split(&whole).unwrap(), states);
        let reopened = TransactionalOpenMlsStorage::from_checkpoint(&whole).unwrap();
        assert_eq!(reopened.export_checkpoint().unwrap(), whole);
    }

    #[test]
    fn a_transaction_changes_only_the_state_it_opened() {
        let (alice, chat, mut states) = alice_with_a_chat();
        let before = states.clone();

        let storage =
            TransactionalOpenMlsStorage::open(&states, MlsScope::group(chat.as_bytes())).unwrap();
        pairwise::encrypt(&alice, &storage, chat, b"hello").unwrap();
        storage.save(&mut states).unwrap();

        assert_ne!(states[0], before[0]);
        assert_eq!(states[1], before[1]);
    }

    #[test]
    fn a_deleted_chat_leaves_nothing() {
        let (_, chat, mut states) = alice_with_a_chat();
        let storage =
            TransactionalOpenMlsStorage::open(&states, MlsScope::group(chat.as_bytes())).unwrap();
        pairwise::delete(&storage, chat).unwrap();
        storage.save(&mut states).unwrap();
        assert!(!holds_group(&states, chat.as_bytes()));
        assert_eq!(states.len(), 1);
    }

    #[test]
    fn state_outside_the_scope_is_an_error_and_not_missing() {
        let (alice, chat, states) = alice_with_a_chat();
        let storage = TransactionalOpenMlsStorage::open(&states, MlsScope::groups([])).unwrap();
        let failed = |error| matches!(error, Error::Serialization);
        assert!(failed(
            pairwise::encrypt(&alice, &storage, chat, b"hello").unwrap_err()
        ));
        assert!(failed(storage.key_packages().unwrap_err()));
    }

    #[test]
    fn a_chat_that_was_not_opened_is_never_overwritten() {
        let (alice, chat, mut states) = alice_with_a_chat();
        let before = states.clone();
        let storage =
            TransactionalOpenMlsStorage::open(&states, MlsScope::group(chat.as_bytes())).unwrap();
        pairwise::encrypt(&alice, &storage, chat, b"hello").unwrap();
        let encoded = storage.export_checkpoint().unwrap();
        let unopened = TransactionalOpenMlsStorage::from_checkpoint(&encoded).unwrap();
        let blind = TransactionalOpenMlsStorage::new();
        let moved = std::mem::take(&mut *unopened.provider().storage().values.write().unwrap());
        *blind.provider().storage().values.write().unwrap() = moved;
        assert!(matches!(blind.save(&mut states), Err(Error::Serialization)));
        assert_eq!(states, before);
    }
}

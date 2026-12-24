// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Taking in sealed entries, and what this device remembers of the keys that
//! opened them.

use super::fact::HistoryFact;
use super::key::{EntryKeys, HistoryKey};
use super::merge::{Applied, Merge};
use super::removals::Removal;
use super::seal::SealedEntry;
use super::state::FACTS_VERSION;
use super::sync::HistorySync;
use super::{History, HistoryError, HistoryOrigin};

/// Entries taken in, or sent, in one step.
pub(super) const BATCH: usize = 100;
/// Unknown keys remembered. A store can make up any number of key ids.
const MAX_WAITING_KEYS: usize = 64;

impl History {
    /// Stops before anything is read from or sent to another account's store.
    pub(super) fn note_owner(&self, owner: Vec<u8>) -> Result<(), HistoryError> {
        self.change(|merge| {
            if merge
                .state
                .owner
                .as_ref()
                .is_some_and(|known| *known != owner)
            {
                return Err(HistoryError::OtherOwner);
            }
            merge.state.owner = Some(owner);
            merge.state.store_used = true;
            Ok(())
        })
    }

    /// Takes in entries that did not come from this person's own store, such
    /// as another device's. They never change what this device already holds,
    /// apart from deleting.
    pub fn import(
        &mut self,
        entries: &[SealedEntry],
        keys: &[HistoryKey],
        origin: HistoryOrigin,
    ) -> Result<HistorySync, HistoryError> {
        let mut done = HistorySync::default();
        for page in entries.chunks(BATCH) {
            self.import_page(page, keys, origin, None, &mut done)?;
        }
        done.waiting_for_keys = !self.state()?.waiting.is_empty();
        Ok(done)
    }

    /// Whether the store has to be read from the start once more.
    pub(super) fn start_over(&mut self) -> Result<bool, HistoryError> {
        self.change(|merge| {
            let read_again = std::mem::take(&mut merge.state.read_again);
            if read_again {
                merge.state.cursor = None;
            }
            Ok(read_again)
        })
    }

    /// Entries and the cursor after them are saved together.
    pub(super) fn import_page(
        &mut self,
        entries: &[SealedEntry],
        ring: &[HistoryKey],
        origin: HistoryOrigin,
        cursor: Option<Vec<u8>>,
        done: &mut HistorySync,
    ) -> Result<(), HistoryError> {
        let ring: Vec<EntryKeys> = ring.iter().map(EntryKeys::of).collect();
        let (imported, refused) = self.change(|merge| {
            let (mut imported, mut refused) = (0, 0);
            for entry in entries {
                match import_one(merge, &ring, entry, origin)? {
                    Some(Applied::Kept) => imported += 1,
                    Some(Applied::Refused) => refused += 1,
                    Some(Applied::Dead | Applied::TooLate) | None => {}
                }
            }
            if cursor.is_some() {
                merge.state.cursor = cursor;
            }
            Ok((imported, refused))
        })?;
        done.imported += imported;
        done.refused += refused;
        Ok(())
    }

    /// Remembers the keys in use. When one arrives that entries were waiting
    /// for, the store is read again from the start.
    pub(super) fn note_keys(&mut self, ring: &[HistoryKey]) -> Result<(), HistoryError> {
        self.change(|merge| {
            let state = &mut merge.state;
            for key in ring {
                let id = key.id();
                if !state.knows(id) {
                    state.known_keys.push((id, key.created_at_ms()));
                }
                if state.waiting.contains(&id) || state.lost_keys.contains(&id) {
                    state.waiting.retain(|waiting| *waiting != id);
                    state.lost_keys.retain(|lost| *lost != id);
                    state.cursor = None;
                }
            }
            Ok(())
        })
    }

    /// When a known key is gone from the key store, a new device cannot open
    /// what it sealed. So everything is sent again, under a key that is there.
    pub(super) fn note_lost_keys(&mut self, ring: &[HistoryKey]) -> Result<(), HistoryError> {
        self.change(|merge| {
            let state = &mut merge.state;
            let lost: Vec<_> = state
                .known_keys
                .iter()
                .map(|(id, _)| *id)
                .filter(|id| {
                    !state.dead_keys.contains(id)
                        && !state.lost_keys.contains(id)
                        && !ring.iter().any(|key| key.id() == *id)
                })
                .collect();
            if lost.is_empty() {
                return Ok(());
            }
            state.lost_keys.extend(lost);
            merge.rows.send_all_again()
        })
    }

    /// A newer version reads the store again for facts an older one skipped.
    pub(super) fn note_version(&self) -> Result<(), HistoryError> {
        self.change(|merge| {
            let state = &mut merge.state;
            match state.facts_version.cmp(&FACTS_VERSION) {
                std::cmp::Ordering::Less => {
                    state.facts_version = FACTS_VERSION;
                    state.cursor = None;
                    Ok(())
                }
                std::cmp::Ordering::Equal => Ok(()),
                std::cmp::Ordering::Greater => Err(HistoryError::Newer),
            }
        })
    }
}

/// `None` for an entry whose key is missing, or a fact that only a newer
/// version understands.
fn import_one(
    merge: &mut Merge<'_>,
    ring: &[EntryKeys],
    entry: &SealedEntry,
    origin: HistoryOrigin,
) -> Result<Option<Applied>, HistoryError> {
    let state = &mut merge.state;
    if state.wipe.is_none() && state.dead_keys.contains(&entry.key_id) {
        if state.store_used {
            merge
                .rows
                .queue_removal(&Removal::Entry(entry.name), None)?;
        }
        return Ok(None);
    }
    let Some(keys) = ring.iter().find(|keys| keys.id == entry.key_id) else {
        if !state.knows(entry.key_id)
            && !state.waiting.contains(&entry.key_id)
            && state.waiting.len() < MAX_WAITING_KEYS
        {
            state.waiting.push(entry.key_id);
        }
        return Ok(None);
    };
    let Some(plaintext) = keys.open(entry.name, &entry.bytes) else {
        return Ok(Some(Applied::Refused));
    };
    let Some(fact) = HistoryFact::decode(&plaintext) else {
        return Ok(None);
    };
    if keys.name(fact.id()) != entry.name {
        return Ok(Some(Applied::Refused));
    }
    merge.apply(fact, origin).map(Some)
}

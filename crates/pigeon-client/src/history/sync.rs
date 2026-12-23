// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Exchanging sealed entries with a store. Whatever stopped the last sync, the
//! next one goes on from what this device and the store hold.

use super::fact::HistoryFact;
use super::key::{writer, EntryKeys, HistoryKey, HistoryKeyId};
use super::merge::{Applied, Merge};
use super::rows::Removal;
use super::seal::SealedEntry;
use super::state::FACTS_VERSION;
use super::store::{Changes, HistoryKeys, HistoryStore};
use super::{History, HistoryError, HistoryOrigin};

const BATCH: usize = 100;
/// Pages one sync reads, so a store that never ends cannot hold the client.
const MAX_PAGES: usize = 100;
/// Unknown keys remembered. A store can make up any number of key ids.
const MAX_WAITING_KEYS: usize = 64;

/// What one sync did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HistorySync {
    /// Entries from the store that this device now holds.
    pub imported: usize,
    /// Entries that do not open, or that change a message their writer did
    /// not send. Someone altered them. They change nothing.
    pub refused: usize,
    /// The store holds entries whose keys have not reached this device. When
    /// it has no key at all, nothing was sent, and no new key was made.
    pub waiting_for_keys: bool,
    /// The store has more to give. Sync again.
    pub more: bool,
}

impl History {
    /// Takes in what the store has, then sends what it lacks.
    pub fn sync(
        &mut self,
        keys: &dyn HistoryKeys,
        store: &dyn HistoryStore,
        now_ms: i64,
    ) -> Result<HistorySync, HistoryError> {
        if !self.state()?.store_used {
            self.change(|merge| {
                merge.state.store_used = true;
                Ok(())
            })?;
        }
        if !self.finish_wipe(keys, store)? {
            return Ok(HistorySync {
                more: true,
                ..HistorySync::default()
            });
        }
        let mut ring = keys.all()?;
        self.note_keys(&ring)?;
        let mut done = HistorySync::default();
        self.pull(&ring, store, &mut done)?;
        // Another device's deletion of everything may have just arrived.
        let state = self.state()?;
        ring.retain(|key| !state.dead_keys.contains(&key.id()));
        done.waiting_for_keys = !state.waiting.is_empty();
        if ring.is_empty() {
            if done.waiting_for_keys || self.rows().outbox(1)?.is_empty() {
                return Ok(done);
            }
            let key = HistoryKey::newer_than(state.newest_key_ms(), now_ms)?;
            keys.add(&key)?;
            ring.push(key);
            self.note_keys(&ring)?;
        }
        self.send_removals(&ring, store)?;
        self.send_media(store)?;
        self.send_entries(&ring, store)?;
        Ok(done)
    }

    /// Takes in what the store has that this device has not read.
    fn pull(
        &mut self,
        ring: &[HistoryKey],
        store: &dyn HistoryStore,
        done: &mut HistorySync,
    ) -> Result<(), HistoryError> {
        let mut pages = 0;
        loop {
            let cursor = self.state()?.cursor;
            let Changes {
                entries,
                cursor: next,
                more,
            } = store.changes(cursor.as_deref())?;
            self.import_page(&entries, ring, HistoryOrigin::Store, Some(next), done)?;
            pages += 1;
            if !more || pages == MAX_PAGES {
                done.more = more;
                return Ok(());
            }
        }
    }

    /// Makes a new key that every device writes with from now on, for when a
    /// device leaves. Older entries keep their key, which that device had.
    pub fn rotate_key(
        &mut self,
        keys: &dyn HistoryKeys,
        now_ms: i64,
    ) -> Result<HistoryKeyId, HistoryError> {
        self.note_keys(&keys.all()?)?;
        let key = HistoryKey::newer_than(self.state()?.newest_key_ms(), now_ms)?;
        keys.add(&key)?;
        self.note_keys(std::slice::from_ref(&key))?;
        Ok(key.id())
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

    /// Entries and the cursor after them are saved together.
    fn import_page(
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
                    Some(Applied::Dead) | None => {}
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
    fn note_keys(&mut self, ring: &[HistoryKey]) -> Result<(), HistoryError> {
        self.change(|merge| {
            let state = &mut merge.state;
            for key in ring {
                let id = key.id();
                if !state.known_keys.iter().any(|(known, _)| *known == id) {
                    state.known_keys.push((id, key.created_at_ms()));
                }
                if state.waiting.contains(&id) {
                    state.waiting.retain(|waiting| *waiting != id);
                    state.cursor = None;
                }
            }
            Ok(())
        })
    }

    /// Empties the store after this person deleted everything here. It reads the
    /// store first, to delete what another device put there by then. The new
    /// key is stored first and the old ones are dropped last, so a crash
    /// between any two steps is finished by doing all of them again. Returns
    /// `false` while there is more to read first.
    fn finish_wipe(
        &mut self,
        keys: &dyn HistoryKeys,
        store: &dyn HistoryStore,
    ) -> Result<bool, HistoryError> {
        let state = self.state()?;
        let Some(wipe) = state.wipe else {
            return Ok(true);
        };
        let held = keys.all()?;
        let mut read = HistorySync::default();
        self.pull(&held, store, &mut read)?;
        if read.more {
            return Ok(false);
        }
        self.change(|merge| merge.delete_what_came_from_the_store())?;
        // Keys this device never saw may have sealed entries as well.
        let dead: Vec<HistoryKeyId> = held
            .iter()
            .filter(|key| key.created_at_ms() < wipe.created_at_ms())
            .map(HistoryKey::id)
            .collect();
        keys.add(&wipe)?;
        store.clear()?;
        for id in &dead {
            keys.remove(*id)?;
        }
        self.change(|merge| {
            merge.state.wipe = None;
            merge.state.cursor = None;
            merge.state.waiting.clear();
            for id in dead {
                if !merge.state.dead_keys.contains(&id) {
                    merge.state.dead_keys.push(id);
                }
            }
            merge.rows.send_all_again()?;
            Ok(true)
        })
    }

    fn send_removals(
        &mut self,
        ring: &[HistoryKey],
        store: &dyn HistoryStore,
    ) -> Result<(), HistoryError> {
        let ring: Vec<EntryKeys> = ring.iter().map(EntryKeys::of).collect();
        loop {
            let removals = self.rows().removals(BATCH)?;
            if removals.is_empty() {
                return Ok(());
            }
            let (mut names, mut media) = (Vec::new(), Vec::new());
            for (_, removal) in &removals {
                match removal {
                    // It may have been written under any key.
                    Removal::Fact(id) => names.extend(ring.iter().map(|keys| keys.name(*id))),
                    Removal::Entry(name) => names.push(*name),
                    Removal::Media(id) => media.push(*id),
                }
            }
            if !names.is_empty() {
                store.remove(&names)?;
            }
            if !media.is_empty() {
                store.remove_media(&media)?;
            }
            self.change(|merge| {
                removals
                    .iter()
                    .try_for_each(|(id, _)| merge.rows.removal_done(*id))
            })?;
        }
    }

    /// Chunks go before the entries that name them, so a device that has the
    /// entry finds the chunks.
    fn send_media(&mut self, store: &dyn HistoryStore) -> Result<(), HistoryError> {
        while let Some((id, sealed)) = self.media_outbox()? {
            store.put_media(&id, &sealed)?;
            self.media_sent(&id)?;
        }
        Ok(())
    }

    fn send_entries(
        &mut self,
        ring: &[HistoryKey],
        store: &dyn HistoryStore,
    ) -> Result<(), HistoryError> {
        let Some(key) = writer(ring).map(EntryKeys::of) else {
            return Ok(());
        };
        loop {
            let held = self.rows().outbox(BATCH)?;
            if held.is_empty() {
                return Ok(());
            }
            let entries = held
                .iter()
                .map(|held| key.seal(held.fact.id(), &held.fact.encode()))
                .collect::<Result<Vec<_>, _>>()?;
            store.put(&entries)?;
            self.change(|merge| {
                held.iter()
                    .try_for_each(|held| merge.rows.sent_to_store(held.fact.id()))
            })?;
        }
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
    // Until the store is emptied, what is in it still has to be deleted.
    if state.wipe.is_none() && state.dead_keys.contains(&entry.key_id) {
        merge.queue(Removal::Entry(entry.name))?;
        return Ok(None);
    }
    let Some(keys) = ring.iter().find(|keys| keys.id == entry.key_id) else {
        if !state.waiting.contains(&entry.key_id) && state.waiting.len() < MAX_WAITING_KEYS {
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

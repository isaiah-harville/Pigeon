// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Exchanging sealed entries with a store. Whatever stopped the last sync, the
//! next one goes on from what this device and the store hold.

use super::fact::{HistoryFact, MessageRef};
use super::key::{EntryKeys, HistoryKey, HistoryKeyId, writer};
use super::merge::{Applied, Merge};
use super::removals::Removal;
use super::seal::SealedEntry;
use super::state::FACTS_VERSION;
use super::store::{Changes, HistoryKeys, HistoryStore, MediaId};
use super::{History, HistoryError, HistoryOrigin, HistoryStoreError};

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

/// Lends the history for one short step at a time, so that nothing waits for
/// it while a sync waits for a store. What happens between two steps is
/// recorded as usual, and the steps allow for it.
pub(crate) trait Lend {
    type Error;

    fn step<T>(
        &mut self,
        step: impl FnOnce(&mut History) -> Result<T, HistoryError>,
    ) -> Result<T, Self::Error>;

    fn failed(error: HistoryError) -> Self::Error;
}

impl Lend for History {
    type Error = HistoryError;

    fn step<T>(
        &mut self,
        step: impl FnOnce(&mut History) -> Result<T, HistoryError>,
    ) -> Result<T, HistoryError> {
        step(self)
    }

    fn failed(error: HistoryError) -> HistoryError {
        error
    }
}

/// A history on its way to one store. Only one sync may run at a time.
pub(crate) struct Syncer<'a, L> {
    pub(crate) lent: &'a mut L,
    pub(crate) keys: &'a dyn HistoryKeys,
    pub(crate) store: &'a dyn HistoryStore,
}

fn from_host<L: Lend, T>(result: Result<T, HistoryStoreError>) -> Result<T, L::Error> {
    result.map_err(|error| L::failed(error.into()))
}

impl<L: Lend> Syncer<'_, L> {
    /// Takes in what the store has, then sends what it lacks. It removes and
    /// sends nothing before it read the store to the end, because what it has
    /// not read can show that a deletion came too late.
    pub(crate) fn sync(&mut self, now_ms: i64) -> Result<HistorySync, L::Error> {
        self.check_owner()?;
        if !self.finish_wipe()? {
            return Ok(HistorySync {
                more: true,
                ..HistorySync::default()
            });
        }
        let mut ring = from_host::<L, _>(self.keys.all())?;
        self.lent.step(|history| history.note_keys(&ring))?;
        let mut done = HistorySync::default();
        self.pull(&ring, &mut done)?;
        if !done.more {
            self.lent.step(|history| history.note_lost_keys(&ring))?;
        }
        let (state, idle) = self
            .lent
            .step(|history| Ok((history.state()?, history.rows().outbox(1)?.is_empty())))?;
        ring.retain(|key| !state.dead_keys.contains(&key.id()));
        done.waiting_for_keys = !state.waiting.is_empty();
        if done.more {
            return Ok(done);
        }
        if ring.is_empty() {
            if done.waiting_for_keys || idle {
                return Ok(done);
            }
            let key = HistoryKey::newer_than(state.newest_key_ms(), now_ms).map_err(L::failed)?;
            from_host::<L, _>(self.keys.add(&key))?;
            ring.push(key);
            self.lent.step(|history| history.note_keys(&ring))?;
        }
        self.send_removals(&ring)?;
        self.send_media()?;
        self.send_entries(&ring)?;
        Ok(done)
    }

    fn check_owner(&mut self) -> Result<(), L::Error> {
        let owner = from_host::<L, _>(self.store.owner())?;
        self.lent.step(|history| history.note_owner(owner))
    }

    /// Takes in what the store has that this device has not read.
    fn pull(&mut self, ring: &[HistoryKey], done: &mut HistorySync) -> Result<(), L::Error> {
        let mut pages = 0;
        loop {
            let cursor = self.lent.step(|history| Ok(history.state()?.cursor))?;
            let Changes {
                entries,
                cursor: next,
                more,
            } = from_host::<L, _>(self.store.changes(cursor.as_deref()))?;
            self.lent.step(|history| {
                history.import_page(&entries, ring, HistoryOrigin::Store, Some(next), done)
            })?;
            pages += 1;
            if !more || pages == MAX_PAGES {
                done.more = more || self.lent.step(|history| history.start_over())?;
                return Ok(());
            }
        }
    }

    /// Makes a new key that every device writes with from now on, for when a
    /// device leaves. Older entries keep their key, which that device had.
    pub(crate) fn rotate_key(&mut self, now_ms: i64) -> Result<HistoryKeyId, L::Error> {
        self.check_owner()?;
        let ring = from_host::<L, _>(self.keys.all())?;
        let newest = self.lent.step(|history| {
            history.note_keys(&ring)?;
            Ok(history.state()?.newest_key_ms())
        })?;
        let key = HistoryKey::newer_than(newest, now_ms).map_err(L::failed)?;
        from_host::<L, _>(self.keys.add(&key))?;
        self.lent
            .step(|history| history.note_keys(std::slice::from_ref(&key)))?;
        Ok(key.id())
    }

    /// Goes on with the store as it is now: another account's, or one that the
    /// person emptied. The next sync reads all of it and sends it everything
    /// this device holds.
    pub(crate) fn restart(&mut self) -> Result<(), L::Error> {
        from_host::<L, _>(self.store.restore())?;
        let owner = from_host::<L, _>(self.store.owner())?;
        self.lent.step(|history| {
            history.change(|merge| {
                if merge.state.owner.as_ref() != Some(&owner) {
                    merge.leave_store()?;
                }
                merge.state.owner = Some(owner);
                merge.state.store_used = true;
                merge.state.cursor = None;
                merge.state.waiting.clear();
                merge.rows.send_all_again()
            })
        })
    }

    /// Empties the store after this person deleted everything here. It reads the
    /// store first, to delete what another device put there by then. The new
    /// key is stored first and the old ones are dropped last, so a crash
    /// between any two steps is finished by doing all of them again. Returns
    /// `false` while there is more to do first.
    fn finish_wipe(&mut self) -> Result<bool, L::Error> {
        let Some(wipe) = self.lent.step(|history| Ok(history.state()?.wipe))? else {
            return Ok(true);
        };
        let held = from_host::<L, _>(self.keys.all())?;
        let mut read = HistorySync::default();
        self.pull(&held, &mut read)?;
        if read.more {
            return Ok(false);
        }
        self.lent
            .step(|history| history.change(|merge| merge.delete_what_came_from_the_store()))?;
        let dead: Vec<HistoryKeyId> = held
            .iter()
            .filter(|key| key.created_at_ms() < wipe.created_at_ms())
            .map(HistoryKey::id)
            .collect();
        from_host::<L, _>(self.keys.add(&wipe))?;
        from_host::<L, _>(self.store.clear())?;
        for id in &dead {
            from_host::<L, _>(self.keys.remove(*id))?;
        }
        self.lent.step(|history| {
            history.change(|merge| {
                let current = merge.state.wipe.as_ref() == Some(&wipe);
                if current {
                    merge.state.wipe = None;
                }
                merge.state.cursor = None;
                merge.state.waiting.clear();
                for id in dead {
                    if !merge.state.dead_keys.contains(&id) {
                        merge.state.dead_keys.push(id);
                    }
                }
                merge.rows.send_all_again()?;
                Ok(current)
            })
        })
    }

    fn send_removals(&mut self, ring: &[HistoryKey]) -> Result<(), L::Error> {
        let ring: Vec<EntryKeys> = ring.iter().map(EntryKeys::of).collect();
        loop {
            let removals = self.lent.step(|history| history.rows().removals(BATCH))?;
            if removals.is_empty() {
                return Ok(());
            }
            let (mut names, mut media) = (Vec::new(), Vec::new());
            for (_, removal) in &removals {
                match removal {
                    Removal::Fact(id) => names.extend(ring.iter().map(|keys| keys.name(*id))),
                    Removal::Entry(name) => names.push(*name),
                    Removal::Media(id) => media.push(*id),
                }
            }
            if !names.is_empty() {
                from_host::<L, _>(self.store.remove(&names))?;
            }
            if !media.is_empty() {
                from_host::<L, _>(self.store.remove_media(&media))?;
            }
            self.lent.step(|history| {
                history.change(|merge| {
                    removals
                        .iter()
                        .try_for_each(|(id, _)| merge.rows.removal_done(*id))
                })
            })?;
        }
    }

    /// Chunks go before the entries that name them, so a device that has the
    /// entry finds the chunks.
    fn send_media(&mut self) -> Result<(), L::Error> {
        while let Some((id, sealed)) = self.lent.step(|history| history.media_outbox())? {
            from_host::<L, _>(self.store.put_media(&id, &sealed))?;
            self.lent.step(|history| history.media_sent(&id))?;
        }
        Ok(())
    }

    /// What another device only said stays here: from the store, the person's
    /// other devices would take it as their own.
    fn send_entries(&mut self, ring: &[HistoryKey]) -> Result<(), L::Error> {
        let Some(key) = writer(ring).map(EntryKeys::of) else {
            return Ok(());
        };
        loop {
            let held = self.lent.step(|history| history.rows().outbox(BATCH))?;
            if held.is_empty() {
                return Ok(());
            }
            let entries = held
                .iter()
                .filter(|held| !held.origin.is_word())
                .map(|held| key.seal(held.fact.id(), &held.fact.encode()))
                .collect::<Result<Vec<_>, _>>()
                .map_err(L::failed)?;
            if !entries.is_empty() {
                from_host::<L, _>(self.store.put(&entries))?;
            }
            self.lent.step(|history| {
                history.change(|merge| {
                    held.iter()
                        .try_for_each(|held| merge.rows.sent_to_store(&held.fact))
                })
            })?;
        }
    }

    /// Brings the chunks of a kept attachment that this device lacks.
    pub(crate) fn fetch_media(
        &mut self,
        message: &MessageRef,
        index: usize,
        missing: Vec<MediaId>,
    ) -> Result<(), L::Error> {
        for id in missing {
            let sealed = from_host::<L, _>(self.store.media(&id))?
                .ok_or_else(|| L::failed(HistoryError::MediaMissing))?;
            self.lent.step(|history| {
                if history.missing_media(message, index)?.contains(&id) {
                    history.keep_media(&id, &sealed)?;
                }
                Ok(())
            })?;
        }
        Ok(())
    }
}

impl History {
    /// Stops before anything is read from or sent to another account's store.
    fn note_owner(&self, owner: Vec<u8>) -> Result<(), HistoryError> {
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
    fn start_over(&mut self) -> Result<bool, HistoryError> {
        self.change(|merge| {
            let read_again = std::mem::take(&mut merge.state.read_again);
            if read_again {
                merge.state.cursor = None;
            }
            Ok(read_again)
        })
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
    fn note_keys(&mut self, ring: &[HistoryKey]) -> Result<(), HistoryError> {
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
    fn note_lost_keys(&mut self, ring: &[HistoryKey]) -> Result<(), HistoryError> {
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

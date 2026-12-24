// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Exchanging sealed entries with a store. Whatever stopped the last sync, the
//! next one goes on from what this device and the store hold.

use super::fact::MessageRef;
use super::intake::BATCH;
use super::key::{EntryKeys, HistoryKey, HistoryKeyId, writer};
use super::recovery::KeyRing;
use super::removals::Removal;
use super::store::{Changes, HistoryStore, MediaId};
use super::{History, HistoryError, HistoryOrigin, HistoryStoreError};

/// Pages one sync reads, so a store that never ends cannot hold the client.
const MAX_PAGES: usize = 100;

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
    pub(crate) keys: KeyRing<'a>,
    pub(crate) store: &'a dyn HistoryStore,
}

pub(super) fn from_host<L: Lend, T>(result: Result<T, HistoryStoreError>) -> Result<T, L::Error> {
    result.map_err(|error| L::failed(error.into()))
}

impl<L: Lend> Syncer<'_, L> {
    /// Takes in what the store has, then sends what it lacks. It removes and
    /// sends nothing before it read the store to the end, because what it has
    /// not read can show that a deletion came too late.
    ///
    /// A backup without shared keys is read only to restore it. Each device
    /// writes its own copy of a message there, under keys the others lack.
    pub(crate) fn sync(&mut self, now_ms: i64) -> Result<HistorySync, L::Error> {
        let mut done = HistorySync::default();
        if self.is_idle()? {
            return Ok(done);
        }
        self.check_owner()?;
        let mut ring = self.ring()?;
        let mut is_copy_there = self.settle_recovery()?;
        if self.has_no_place()? {
            self.close_recovery_keys()?;
            return Ok(done);
        }
        if !self.finish_wipe(&mut ring)? {
            done.more = true;
            return Ok(done);
        }
        self.lent.step(|history| history.note_keys(&ring))?;
        self.keep_recovery_copy(&ring, &mut is_copy_there, None)?;
        self.close_recovery_keys()?;
        self.make_wanted_key(&mut ring, now_ms)?;
        if self.reads_store()? {
            self.pull(&ring, &mut done)?;
        }
        if !done.more {
            self.finish_reading(&ring)?;
            self.forget_unopened()?;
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
            self.add_newest_key(&mut ring, now_ms)?;
        }
        self.keep_recovery_copy(&ring, &mut is_copy_there, None)?;
        self.send_removals(&ring)?;
        self.send_media()?;
        self.send_entries(&ring)?;
        self.keep_recovery_copy(&ring, &mut is_copy_there, Some((now_ms, !idle)))?;
        Ok(done)
    }

    pub(super) fn check_owner(&mut self) -> Result<(), L::Error> {
        let owner = from_host::<L, _>(self.store.owner())?;
        self.lent.step(|history| history.note_owner(owner))
    }

    /// Takes in what the store has that this device has not read.
    pub(super) fn pull(
        &mut self,
        ring: &[HistoryKey],
        done: &mut HistorySync,
    ) -> Result<(), L::Error> {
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
        let mut ring = self.ring()?;
        self.lent.step(|history| history.note_keys(&ring))?;
        self.add_newest_key(&mut ring, now_ms)
    }

    /// Adds a key that is newer than any this device knows.
    pub(super) fn add_newest_key(
        &mut self,
        ring: &mut Vec<HistoryKey>,
        now_ms: i64,
    ) -> Result<HistoryKeyId, L::Error> {
        let newest = self
            .lent
            .step(|history| Ok(history.state()?.newest_key_ms()))?;
        let key = HistoryKey::newer_than(newest, now_ms).map_err(L::failed)?;
        self.add_key(&key)?;
        self.lent
            .step(|history| history.note_keys(std::slice::from_ref(&key)))?;
        let id = key.id();
        ring.push(key);
        Ok(id)
    }

    /// Goes on with the store as it is now: another account's, or one that the
    /// person emptied. The next sync reads all of it and sends it everything
    /// this device holds.
    pub(crate) fn restart(&mut self) -> Result<(), L::Error> {
        from_host::<L, _>(self.store.restore())?;
        let owner = from_host::<L, _>(self.store.owner())?;
        let is_shared = self.keys.is_shared();
        self.lent.step(|history| {
            history.change(|merge| {
                if merge.state.owner.as_ref() != Some(&owner) {
                    merge.leave_store()?;
                    merge.state.recovery.leave_store(is_shared);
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
    fn finish_wipe(&mut self, ring: &mut Vec<HistoryKey>) -> Result<bool, L::Error> {
        let Some(wipe) = self.lent.step(|history| Ok(history.state()?.wipe))? else {
            return Ok(true);
        };
        if self.keys.is_shared() {
            let mut read = HistorySync::default();
            self.pull(ring, &mut read)?;
            if read.more {
                return Ok(false);
            }
            self.lent
                .step(|history| history.change(|merge| merge.delete_what_came_from_the_store()))?;
        }
        let dead: Vec<HistoryKeyId> = ring
            .iter()
            .filter(|key| key.created_at_ms() < wipe.created_at_ms())
            .map(HistoryKey::id)
            .collect();
        self.add_key(&wipe)?;
        self.clear_copies()?;
        from_host::<L, _>(self.store.clear())?;
        self.clear_copies()?;
        for id in &dead {
            self.remove_key(*id)?;
        }
        ring.retain(|key| !dead.contains(&key.id()) && key.id() != wipe.id());
        ring.push(wipe.clone());
        self.lent.step(|history| {
            history.change(|merge| {
                let current = merge.state.wipe.as_ref() == Some(&wipe);
                if current {
                    merge.state.wipe = None;
                }
                merge.state.cursor = None;
                merge.state.recovery.forget_copy();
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

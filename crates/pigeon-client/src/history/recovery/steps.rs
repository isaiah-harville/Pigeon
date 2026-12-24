// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! The parts of a sync that keep a backup, and restoring from one.

use sha2::{Digest, Sha256};

use super::setup::{MAX_RESTORED_KEYS, Opened, Setup, closed_error, open};
use super::state::Closing;
use super::wire::Copied;
use super::{RecoveryCopy, RecoveryError, RecoveryKey, RecoveryState};
use crate::history::key::{HistoryKey, writer};
use crate::history::sync::from_host;
use crate::history::{Lend, Syncer};

/// How old the date of a backup may get while there is nothing to send.
const DAY_MS: i64 = 24 * 60 * 60 * 1000;

/// A backup that a recovery key opens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HistoryBackup {
    /// Up to when the last device had backed up everything, or `None` if none
    /// ever finished. Show it: a store can hand out an old backup.
    pub backed_up_at_ms: Option<i64>,
}

impl RecoveryState {
    pub(super) fn is_copy_in(&self, copies: &[RecoveryCopy]) -> bool {
        self.copied.as_ref().is_some_and(|copied| {
            copies.iter().any(|copy| {
                Some(copy.name) == self.slot && digest_of(&[&copy.bytes]) == copied.digest
            })
        })
    }

    /// What this device's copy should hold.
    fn contents(&self, setup: &Setup, keys: &[HistoryKey]) -> Vec<u8> {
        let mut ids: Vec<[u8; 16]> = keys.iter().map(|key| key.id().0).collect();
        ids.sort_unstable();
        ids.insert(0, setup.id);
        ids.extend(self.wipe.map(|wipe| wipe.id));
        digest_of(&ids.iter().map(|id| id.as_slice()).collect::<Vec<_>>())
    }
}

fn digest_of(parts: &[&[u8]]) -> Vec<u8> {
    let mut hash = Sha256::new();
    parts.iter().for_each(|part| hash.update(part));
    hash.finalize().to_vec()
}

impl<L: Lend> Syncer<'_, L> {
    fn recovery(&mut self) -> Result<RecoveryState, L::Error> {
        self.lent.step(|history| Ok(history.state()?.recovery))
    }

    /// Whether this device writes nowhere: it shares no keys, and no recovery
    /// key would open what it sends.
    pub(in crate::history) fn has_no_place(&mut self) -> Result<bool, L::Error> {
        Ok(!self.keys.is_shared() && self.recovery()?.setup.is_none())
    }

    pub(in crate::history) fn is_idle(&mut self) -> Result<bool, L::Error> {
        Ok(self.has_no_place()? && self.recovery()?.closing.is_empty())
    }

    pub(in crate::history) fn reads_store(&mut self) -> Result<bool, L::Error> {
        Ok(self.keys.is_shared() || self.recovery()?.is_restoring)
    }

    /// Learns which recovery key is in use. Returns whether this device's copy
    /// for it is in the store. A caller reads its keys first: a key made after
    /// a recovery key was closed must not be sealed to that one.
    pub(in crate::history) fn settle_recovery(&mut self) -> Result<bool, L::Error> {
        let shared = self.shared_setups()?;
        let recovery = self.recovery()?;
        if shared.is_empty() && recovery.setup.is_none() && recovery.closing.is_empty() {
            return Ok(false);
        }
        let copies = from_host::<L, _>(self.store.recovery_copies())?;
        let given = self.keys.is_shared().then_some(shared.as_slice());
        let is_there = self
            .lent
            .step(|history| history.change(|merge| merge.settle_recovery(given, &copies)))?;
        if let Some(setup) = self.recovery()?.setup {
            if shared.iter().all(|held| held.id != setup.id) {
                self.share_setup(&setup)?;
            }
        }
        Ok(is_there)
    }

    /// Seals this device's keys to the recovery key, unless its copy already
    /// has them. It goes to the store before any entry that needs it, without a
    /// date when the store lacks entries. `sent` gives the time once everything
    /// was sent, and whether that was anything. If another device emptied the
    /// store in the meantime, the next sync starts over.
    pub(in crate::history) fn keep_recovery_copy(
        &mut self,
        ring: &[HistoryKey],
        is_there: &mut bool,
        sent: Option<(i64, bool)>,
    ) -> Result<(), L::Error> {
        let (recovery, dead) = self.lent.step(|history| {
            let state = history.state()?;
            Ok((state.recovery, state.dead_keys))
        })?;
        let (Some(setup), Some(slot)) = (&recovery.setup, recovery.slot) else {
            return Ok(());
        };
        let keys: Vec<HistoryKey> = ring
            .iter()
            .filter(|key| !dead.contains(&key.id()))
            .cloned()
            .collect();
        if keys.is_empty() {
            return Ok(());
        }
        let contents = recovery.contents(setup, &keys);
        let copied = recovery.copied.as_ref();
        let dated = copied
            .filter(|_| *is_there)
            .map_or(0, |copied| copied.at_ms);
        let is_current = *is_there && copied.is_some_and(|copied| copied.contents == contents);
        let at_ms = match sent {
            Some((now_ms, sent_any)) if sent_any || now_ms - dated >= DAY_MS => now_ms,
            _ if is_current => return Ok(()),
            _ => dated,
        };
        if sent.is_some() {
            let copies = from_host::<L, _>(self.store.recovery_copies())?;
            if !recovery.is_copy_in(&copies) {
                return self.change_recovery(RecoveryState::forget_copy);
            }
        }
        let copy = setup
            .seal_copy(slot, at_ms, &keys, recovery.wipe)
            .map_err(L::failed)?;
        from_host::<L, _>(self.store.put_recovery_copy(&copy))?;
        let id = setup.id;
        self.lent.step(|history| {
            history.change(|merge| {
                let recovery = &mut merge.state.recovery;
                if recovery.setup.as_ref().map(|setup| setup.id) == Some(id) {
                    recovery.copied = Some(Copied {
                        contents,
                        digest: digest_of(&[&copy.bytes]),
                        at_ms,
                    });
                }
                Ok(())
            })
        })?;
        *is_there = true;
        Ok(())
    }

    /// Tells everyone that a recovery key is closed, then deletes all that was
    /// sealed to it. The notice stays, for a device that was away.
    ///
    /// When another device closed the key first, its word stands. The entries
    /// stay when the store holds a backup under another key by now. Nobody can
    /// tell whose they are, and those of the closed key open no more. A device
    /// that starts such a backup during the clear misses its copy at its next
    /// sync, and sends everything again.
    pub(in crate::history) fn close_recovery_keys(&mut self) -> Result<(), L::Error> {
        for Closing {
            setup,
            closed,
            at_ms,
            clears,
        } in self.recovery()?.closing
        {
            let notice = setup.seal_notice(closed, at_ms);
            let copies = from_host::<L, _>(self.store.recovery_copies())?;
            let earlier = setup
                .notice(&copies)
                .filter(|earlier| *earlier != (closed, at_ms));
            if earlier.is_none() {
                from_host::<L, _>(self.store.put_recovery_copy(&notice))?;
            }
            let mut copies = from_host::<L, _>(self.store.recovery_copies())?;
            let is_only_backup = !copies
                .iter()
                .any(|copy| copy.is_backup() && !setup.is_claimed_by(copy));
            let is_cleared = clears && earlier.is_none() && is_only_backup;
            if is_cleared {
                from_host::<L, _>(self.store.clear())?;
                copies = from_host::<L, _>(self.store.recovery_copies())?;
            }
            let names: Vec<[u8; 16]> = copies
                .iter()
                .filter(|copy| copy.is_backup() && (is_cleared || setup.is_claimed_by(copy)))
                .map(|copy| copy.name)
                .collect();
            if !names.is_empty() {
                from_host::<L, _>(self.store.remove_recovery_copies(&names))?;
            }
            self.unshare_setup(setup.id)?;
            self.lent.step(|history| {
                history.change(|merge| {
                    merge.state.recovery.closing_done(setup.id, earlier);
                    Ok(())
                })
            })?;
        }
        Ok(())
    }

    /// Makes the history key that a new or a closed recovery key asks for. The
    /// closed one may open every earlier key.
    pub(in crate::history) fn make_wanted_key(
        &mut self,
        ring: &mut Vec<HistoryKey>,
        now_ms: i64,
    ) -> Result<(), L::Error> {
        if !self.recovery()?.wants_key {
            return Ok(());
        }
        self.add_newest_key(ring, now_ms)?;
        self.lent.step(|history| {
            history.change(|merge| {
                merge.state.recovery.wants_key = false;
                Ok(())
            })
        })
    }

    /// After the store was read to the end.
    pub(in crate::history) fn finish_reading(
        &mut self,
        ring: &[HistoryKey],
    ) -> Result<(), L::Error> {
        let is_shared = self.keys.is_shared();
        self.lent.step(|history| {
            if is_shared {
                history.note_lost_keys(ring)?;
            }
            if !history.state()?.recovery.is_restoring {
                return Ok(());
            }
            history.change(|merge| {
                merge.state.recovery.is_restoring = false;
                if is_shared {
                    return Ok(());
                }
                merge.delete_what_came_from_the_store()
            })
        })
    }

    /// Before and after this device empties the store, which held the backups of
    /// other devices too. Each misses its copy at its next sync, and sends
    /// everything again. It goes before, because this device can be lost right
    /// after, and again after, for a device that synced in between.
    pub(in crate::history) fn clear_copies(&mut self) -> Result<(), L::Error> {
        if self.recovery()?.setup.is_none() {
            return Ok(());
        }
        let copies = from_host::<L, _>(self.store.recovery_copies())?;
        let names: Vec<[u8; 16]> = copies
            .iter()
            .filter(|copy| copy.is_backup())
            .map(|copy| copy.name)
            .collect();
        if names.is_empty() {
            return Ok(());
        }
        from_host::<L, _>(self.store.remove_recovery_copies(&names))
    }

    /// Without shared keys, a key that no copy holds never comes.
    pub(in crate::history) fn forget_unopened(&mut self) -> Result<(), L::Error> {
        if self.keys.is_shared() {
            return Ok(());
        }
        self.lent.step(|history| {
            history.change(|merge| {
                merge.state.waiting.clear();
                Ok(())
            })
        })
    }

    fn open_backup(&mut self, key: &RecoveryKey, now_ms: i64) -> Result<Opened, L::Error> {
        let copies = from_host::<L, _>(self.store.recovery_copies())?;
        open(key, &copies, now_ms).map_err(L::failed)
    }

    /// Looks for the backup that `key` opens, and changes nothing.
    pub(crate) fn find_backup(
        &mut self,
        key: &RecoveryKey,
        now_ms: i64,
    ) -> Result<HistoryBackup, L::Error> {
        let opened = self.open_backup(key, now_ms)?;
        Ok(HistoryBackup {
            backed_up_at_ms: opened.backed_up_at_ms,
        })
    }

    /// Takes the history keys from the backup. The next syncs read the store
    /// with them, and then back up here under the same recovery key.
    ///
    /// A holder of an old device can plant a history key in a backup. So this
    /// device first makes one that is newer than all of them, and no device
    /// ever writes with a restored one.
    ///
    /// Without shared keys, a device that has its own backup is refused. What
    /// it once deleted would be deleted from the restored backup too.
    pub(crate) fn restore_backup(
        &mut self,
        key: &RecoveryKey,
        now_ms: i64,
    ) -> Result<HistoryBackup, L::Error> {
        self.check_owner()?;
        let Opened {
            setup,
            keys,
            backed_up_at_ms,
        } = self.open_backup(key, now_ms)?;
        self.settle_recovery()?;
        let is_shared = self.keys.is_shared();
        let dead = self.lent.step(|history| {
            let state = history.state()?;
            if let Some(closed) = state.recovery.how_closed(setup.id) {
                return Err(closed_error(closed).into());
            }
            let in_use = state.recovery.setup.map(|setup| setup.id);
            if !is_shared && in_use.is_some_and(|id| id != setup.id) {
                return Err(RecoveryError::OtherKeyInUse.into());
            }
            Ok(state.dead_keys)
        })?;
        self.close_recovery_keys()?;
        let mut ring = self.ring()?;
        self.add_newest_key(&mut ring, now_ms)?;
        let limit = writer(&ring).map_or(0, |key| key.created_at_ms().saturating_sub(1));
        let has_room_for = MAX_RESTORED_KEYS.saturating_sub(ring.len());
        for key in keys
            .into_iter()
            .filter(|key| ring.iter().all(|held| held.id() != key.id()))
            .filter(|key| !dead.contains(&key.id()))
            .take(has_room_for)
        {
            self.add_key(&key.made_by(limit))?;
        }
        self.lent.step(|history| {
            history.change(|merge| {
                merge.state.cursor = None;
                if !is_shared && merge.state.recovery.setup.is_none() {
                    merge.forget_wipe()?;
                }
                let recovery = &mut merge.state.recovery;
                recovery.is_restoring = true;
                recovery.wants_key = false;
                if recovery.setup.is_none() {
                    recovery.use_setup(setup);
                }
                Ok(())
            })
        })?;
        Ok(HistoryBackup { backed_up_at_ms })
    }
}

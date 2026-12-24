// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! What a device remembers about its recovery key, and what the user asks of
//! it. These steps are local. The next sync carries them to the store.

use std::cmp::Reverse;

use super::setup::{Closed, Setup, WipeMark};
use super::wire::{ClosedKey, Copied};
use super::{RecoveryCopy, RecoveryError, RecoveryKey};
use crate::history::fact::HistoryFact;
use crate::history::key::{HistoryKey, random_id};
use crate::history::merge::Merge;
use crate::history::{History, HistoryError, HistoryOrigin};

/// A recovery key on its way out.
#[derive(Clone)]
pub(super) struct Closing {
    pub(super) setup: Setup,
    pub(super) closed: Closed,
    pub(super) at_ms: i64,
    /// Whether the entries go too: this device turned its own backup off.
    pub(super) clears: bool,
}

#[derive(Clone, Default)]
pub(in crate::history) struct RecoveryState {
    /// The history keys of a device that shares none.
    pub(super) own_keys: Vec<HistoryKey>,
    /// Whether `copied` was made from `own_keys`.
    pub(super) is_own: bool,
    pub(super) setup: Option<Setup>,
    /// Shown to the user, who has not typed it back.
    pub(super) pending: Option<Setup>,
    pub(super) closing: Vec<Closing>,
    /// Recovery keys that are closed for good, should a key store or an old
    /// backup show one again.
    pub(super) closed: Vec<ClosedKey>,
    pub(super) closed_elsewhere: Option<(Closed, i64)>,
    pub(super) wants_key: bool,
    pub(super) is_restoring: bool,
    /// Names this device's copy.
    pub(super) slot: Option<[u8; 16]>,
    pub(super) copied: Option<Copied>,
    pub(in crate::history) wipe: Option<WipeMark>,
    /// Deletions of everything that this device left behind with a store or a
    /// recovery key. A copy that still names one changes nothing here.
    pub(in crate::history) passed_wipes: Vec<[u8; 16]>,
}

/// Whether what this device writes can be restored with a recovery key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecoveryPhase {
    Off,
    On,
    /// Another device made a new recovery key, so this one no longer backs up.
    /// Ask the user for the new key.
    ReplacedElsewhere {
        at_ms: i64,
    },
    /// Another device turned the backup off and deleted it.
    TurnedOffElsewhere {
        at_ms: i64,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RecoveryStatus {
    pub phase: RecoveryPhase,
    /// When the recovery key in use was made.
    pub made_at_ms: Option<i64>,
    /// Up to when this device backed up everything it holds.
    pub backed_up_at_ms: Option<i64>,
    /// A new key was shown and not confirmed, so it is not in use.
    pub awaits_confirmation: bool,
    /// The store has not heard of the last change yet. Until a sync succeeds,
    /// a replaced key still works and a backup that was turned off is there.
    pub needs_sync: bool,
}

impl RecoveryState {
    /// A deletion on this device is always the newest it knows, whatever the
    /// clock of the device that made the last one said.
    pub(in crate::history) fn note_wipe(&mut self, id: [u8; 16], at_ms: i64, asked_here: bool) {
        let after_known = self.wipe.map(|known| known.at_ms.saturating_add(1));
        let at_ms = at_ms.max(after_known.filter(|_| asked_here).unwrap_or(at_ms));
        if self.wipe.is_none_or(|known| known.at_ms < at_ms) {
            self.wipe = Some(WipeMark { id, at_ms });
        }
    }

    /// Goes on in another account's store. A device that shares its keys takes
    /// the recovery key of that account's key store, if it has one.
    pub(in crate::history) fn leave_store(&mut self, is_shared: bool) {
        *self = Self {
            setup: self.setup.take().filter(|_| !is_shared),
            pending: self.pending.take(),
            passed_wipes: std::mem::take(&mut self.passed_wipes),
            ..Self::default()
        };
    }

    /// Makes sure this device's copy has a name. A device that stops or starts
    /// sharing its keys leaves its earlier copy in place, which opens what it
    /// wrote until then.
    pub(super) fn name_copy(&mut self, is_own: bool) -> Result<(), HistoryError> {
        if self.slot.is_none() || self.is_own != is_own {
            self.slot = Some(random_id()?);
            self.is_own = is_own;
            self.copied = None;
        }
        Ok(())
    }

    pub(super) fn close(&mut self, closing: Closing) {
        let id = closing.setup.id;
        if self.closing.iter().all(|known| known.setup.id != id) {
            self.closing.push(closing);
        }
    }

    /// How this device knows that a recovery key was closed, if it was.
    pub(super) fn how_closed(&self, id: [u8; 16]) -> Option<(Closed, i64)> {
        let closing = self.closing.iter().find(|closing| closing.setup.id == id);
        let closed = self.closed.iter().find(|closed| closed.id == id);
        closing
            .map(|closing| (closing.closed, closing.at_ms))
            .or_else(|| Some((Closed::from_wire(closed?.closed)?, closed?.at_ms)))
    }

    /// `earlier` is how another device closed the key first, if one did. That
    /// device may have emptied the store since, so all is backed up again.
    pub(super) fn closing_done(&mut self, id: [u8; 16], earlier: Option<(Closed, i64)>) {
        if earlier.is_some() {
            self.copied = None;
            if self.setup.is_none() {
                self.closed_elsewhere = earlier;
            }
        }
        if let Some((closed, at_ms)) = earlier.or_else(|| self.how_closed(id)) {
            self.closing.retain(|closing| closing.setup.id != id);
            self.closed.retain(|closed| closed.id != id);
            self.closed.push(ClosedKey {
                id: id.to_vec(),
                closed: closed.to_wire(),
                at_ms,
            });
        }
    }

    pub(in crate::history) fn forget_copy(&mut self) {
        self.copied = None;
    }

    pub(super) fn use_setup(&mut self, setup: Setup) {
        if self.setup.as_ref().map(|held| held.id) != Some(setup.id) {
            self.copied = None;
        }
        self.setup = Some(setup);
        self.closed_elsewhere = None;
    }

    fn status(&self) -> RecoveryStatus {
        let phase = match (&self.setup, self.closed_elsewhere) {
            (Some(_), _) => RecoveryPhase::On,
            (None, Some((Closed::Replaced, at_ms))) => RecoveryPhase::ReplacedElsewhere { at_ms },
            (None, Some((Closed::TurnedOff, at_ms))) => RecoveryPhase::TurnedOffElsewhere { at_ms },
            (None, None) => RecoveryPhase::Off,
        };
        let copied = self.copied.as_ref().map(|copied| copied.at_ms);
        let backed_up = copied.filter(|at_ms| *at_ms > 0 && self.setup.is_some());
        RecoveryStatus {
            phase,
            made_at_ms: self.setup.as_ref().map(|setup| setup.made_at_ms),
            backed_up_at_ms: backed_up,
            awaits_confirmation: self.pending.is_some(),
            needs_sync: !self.closing.is_empty() || self.setup.is_some() && backed_up.is_none(),
        }
    }
}

impl History {
    /// Makes a recovery key for the user to write down. It is not in use, and
    /// an earlier one stays in use, until [`History::confirm_recovery_key`].
    pub(crate) fn create_recovery_key(&self, now_ms: i64) -> Result<RecoveryKey, HistoryError> {
        let key = RecoveryKey::generate()?;
        self.change(|merge| {
            let recovery = &mut merge.state.recovery;
            let made_at_ms = recovery.setup.as_ref().map_or(now_ms, |current| {
                now_ms.max(current.made_at_ms.saturating_add(1))
            });
            recovery.pending = Some(key.setup(made_at_ms)?);
            Ok(())
        })?;
        Ok(key)
    }

    /// Puts the key that was shown last into use, once the user typed it back.
    /// The next sync writes under a new history key, because an earlier
    /// recovery key may open the one in use.
    pub(crate) fn confirm_recovery_key(
        &self,
        typed: &RecoveryKey,
        is_shared: bool,
        now_ms: i64,
    ) -> Result<(), HistoryError> {
        self.change(|merge| {
            let recovery = &mut merge.state.recovery;
            let mut pending = recovery
                .pending
                .clone()
                .ok_or(RecoveryError::NothingToConfirm)?;
            if typed.setup(pending.made_at_ms)? != pending {
                return Err(RecoveryError::NotTheNewKey.into());
            }
            recovery.pending = None;
            let was_on = recovery.setup.is_some();
            recovery.wants_key = true;
            if let Some(setup) = recovery.setup.take() {
                let after_replaced = setup.made_at_ms.saturating_add(1);
                pending.made_at_ms = pending.made_at_ms.max(after_replaced);
                recovery.close(Closing {
                    setup,
                    closed: Closed::Replaced,
                    at_ms: now_ms,
                    clears: false,
                });
            }
            recovery.use_setup(pending);
            if is_shared || was_on {
                return Ok(());
            }
            merge.forget_wipe()
        })
    }

    /// Stops the backup. The next sync deletes it.
    pub(crate) fn turn_off_recovery(
        &self,
        is_shared: bool,
        now_ms: i64,
    ) -> Result<(), HistoryError> {
        self.change(|merge| {
            let recovery = &mut merge.state.recovery;
            recovery.pending = None;
            recovery.closed_elsewhere = None;
            let Some(setup) = recovery.setup.take() else {
                return Ok(());
            };
            recovery.wants_key = is_shared;
            recovery.close(Closing {
                setup,
                closed: Closed::TurnedOff,
                at_ms: now_ms,
                clears: !is_shared,
            });
            if is_shared {
                recovery.copied = None;
                return Ok(());
            }
            merge.forget_backup()
        })
    }

    pub(crate) fn recovery_status(&self) -> Result<RecoveryStatus, HistoryError> {
        Ok(self.state()?.recovery.status())
    }
}

impl Merge<'_> {
    /// Nothing this device stored is of use any more.
    fn forget_backup(&mut self) -> Result<(), HistoryError> {
        self.rows.forget_removals()?;
        let state = &mut *self.state;
        state.wipe = None;
        state.cursor = None;
        state.waiting.clear();
        state.store_used = false;
        let recovery = &mut state.recovery;
        recovery.own_keys.clear();
        recovery.wants_key = false;
        recovery.is_restoring = false;
        recovery.copied = None;
        Ok(())
    }

    /// Takes in what the store and the shared key store say about recovery
    /// keys. The newest one that nobody closed is in use, and every other is
    /// replaced, so devices that each made one agree. Returns whether this
    /// device's copy is in the store as it was written.
    pub(super) fn settle_recovery(
        &mut self,
        shared: Option<&[Setup]>,
        copies: &[RecoveryCopy],
    ) -> Result<bool, HistoryError> {
        if shared.is_none() {
            let recovery = &self.state.recovery;
            let closing = recovery.closing.iter().map(|closing| &closing.setup);
            let heard_with: Vec<Setup> = closing.chain(&recovery.setup).cloned().collect();
            for setup in &heard_with {
                self.follow_wipes(setup, copies)?;
            }
        }
        let recovery = &mut self.state.recovery;
        recovery.name_copy(shared.is_none())?;
        let mut known: Vec<Setup> = shared.unwrap_or_default().to_vec();
        let in_use = recovery.setup.take();
        known.extend(
            in_use
                .clone()
                .filter(|setup| known.iter().all(|other| other.id != setup.id)),
        );
        known.sort_by_key(|setup| Reverse((setup.made_at_ms, Reverse(setup.id))));
        let mut is_turned_off = false;
        let mut newest: Option<Setup> = None;
        for setup in known {
            if recovery.how_closed(setup.id).is_some() {
                continue;
            }
            let was_in_use = in_use.as_ref().map(|setup| setup.id) == Some(setup.id);
            let notice = setup.notice(copies);
            let (closed, at_ms) = match (notice, &newest) {
                (Some(notice), _) => {
                    if was_in_use {
                        recovery.closed_elsewhere = Some(notice);
                        is_turned_off = notice.0 == Closed::TurnedOff;
                    }
                    notice
                }
                (None, Some(newest)) => (Closed::Replaced, newest.made_at_ms),
                (None, None) => {
                    newest = Some(setup);
                    continue;
                }
            };
            recovery.wants_key = true;
            recovery.close(Closing {
                setup,
                closed,
                at_ms,
                clears: false,
            });
        }
        let Some(setup) = newest else {
            recovery.copied = None;
            if is_turned_off && shared.is_none() {
                self.forget_backup()?;
            }
            return Ok(false);
        };
        recovery.setup = in_use;
        recovery.use_setup(setup);
        let is_there = recovery.is_copy_in(copies);
        if shared.is_none() && !is_there {
            self.rows.send_all_again()?;
        }
        Ok(is_there)
    }

    /// Another device deleted all history and emptied the store. A device that
    /// does not read the store hears of it here, also under a recovery key that
    /// is about to close. The device that deleted retired all keys it knew, so
    /// this one makes another.
    fn follow_wipes(&mut self, setup: &Setup, copies: &[RecoveryCopy]) -> Result<(), HistoryError> {
        for wipe in copies
            .iter()
            .filter_map(|copy| setup.read(copy))
            .filter_map(|body| body.wipe())
        {
            let fact = HistoryFact::HistoryDeleted {
                id: wipe.id,
                at_ms: wipe.at_ms,
                dead_keys: Vec::new(),
            };
            let is_passed = self.state.recovery.passed_wipes.contains(&wipe.id);
            if !is_passed && self.rows.get(fact.id())?.is_none() {
                self.apply(fact, HistoryOrigin::Store)?;
                self.state.recovery.wants_key = true;
                self.delete_what_came_from_the_store()?;
            }
        }
        Ok(())
    }
}

// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Emptying the store that a person's devices share, while each device keeps
//! the history it holds.

use super::sync::from_host;
use super::{Lend, Syncer};

impl<L: Lend> Syncer<'_, L> {
    /// Every step can be done again, so a caller that stopped anywhere calls
    /// this once more.
    ///
    /// The history keys stay in the shared key store. If they went, every other
    /// device would take them for lost and send all it holds again.
    pub(crate) fn empty_store(&mut self, now_ms: i64) -> Result<(), L::Error> {
        self.check_owner()?;
        from_host::<L, _>(self.store.restore())?;
        self.settle_recovery()?;
        self.lent.step(|history| {
            history.turn_off_recovery(true, now_ms)?;
            history.change(|merge| merge.rows.send_all_again())
        })?;
        self.close_recovery_keys()?;
        from_host::<L, _>(self.store.clear())?;
        self.lent.step(|history| {
            history.change(|merge| {
                merge.rows.forget_removals()?;
                merge.state.cursor = None;
                merge.state.waiting.clear();
                Ok(())
            })
        })
    }
}

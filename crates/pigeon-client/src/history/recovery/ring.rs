// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Where a device gets the history keys it writes with.

use super::RecoveryState;
use super::setup::Setup;
use crate::history::key::{HistoryKey, HistoryKeyId};
use crate::history::store::HistoryKeys;
use crate::history::sync::from_host;
use crate::history::{Lend, Syncer};

#[derive(Clone, Copy)]
pub(crate) enum KeyRing<'a> {
    /// The person's devices share their keys, and so one history.
    Shared(&'a dyn HistoryKeys),
    /// This device's keys stay in its own database. Only the recovery key
    /// brings them to another device.
    Own,
}

impl KeyRing<'_> {
    pub(crate) fn is_shared(self) -> bool {
        matches!(self, Self::Shared(_))
    }
}

impl<L: Lend> Syncer<'_, L> {
    pub(super) fn change_recovery<T>(
        &mut self,
        change: impl FnOnce(&mut RecoveryState) -> T,
    ) -> Result<T, L::Error> {
        self.lent
            .step(|history| history.change(|merge| Ok(change(&mut merge.state.recovery))))
    }

    /// Keys from the time before this device shared them join the shared ones.
    pub(in crate::history) fn ring(&mut self) -> Result<Vec<HistoryKey>, L::Error> {
        let own = self
            .lent
            .step(|history| Ok(history.state()?.recovery.own_keys))?;
        let KeyRing::Shared(keys) = self.keys else {
            return Ok(own);
        };
        let mut ring = from_host::<L, _>(keys.all())?;
        if own.is_empty() {
            return Ok(ring);
        }
        for key in own {
            if ring.iter().all(|held| held.id() != key.id()) {
                from_host::<L, _>(keys.add(&key))?;
                ring.push(key);
            }
        }
        self.change_recovery(|recovery| recovery.own_keys.clear())?;
        Ok(ring)
    }

    pub(in crate::history) fn add_key(&mut self, key: &HistoryKey) -> Result<(), L::Error> {
        if let KeyRing::Shared(keys) = self.keys {
            return from_host::<L, _>(keys.add(key));
        }
        self.change_recovery(|recovery| {
            if recovery.own_keys.iter().all(|held| held.id() != key.id()) {
                recovery.own_keys.push(key.clone());
            }
        })
    }

    pub(in crate::history) fn remove_key(&mut self, id: HistoryKeyId) -> Result<(), L::Error> {
        if let KeyRing::Shared(keys) = self.keys {
            return from_host::<L, _>(keys.remove(id));
        }
        self.change_recovery(|recovery| recovery.own_keys.retain(|key| key.id() != id))
    }

    pub(super) fn shared_setups(&self) -> Result<Vec<Setup>, L::Error> {
        match self.keys {
            KeyRing::Shared(keys) => from_host::<L, _>(keys.recovery()),
            KeyRing::Own => Ok(Vec::new()),
        }
    }

    pub(super) fn share_setup(&self, setup: &Setup) -> Result<(), L::Error> {
        match self.keys {
            KeyRing::Shared(keys) => from_host::<L, _>(keys.add_recovery(setup)),
            KeyRing::Own => Ok(()),
        }
    }

    pub(super) fn unshare_setup(&self, id: [u8; 16]) -> Result<(), L::Error> {
        match self.keys {
            KeyRing::Shared(keys) => from_host::<L, _>(keys.remove_recovery(id)),
            KeyRing::Own => Ok(()),
        }
    }
}

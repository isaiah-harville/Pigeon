// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! A recovery key for the host's user ([`crate::history::RecoveryKey`]).

use super::{LentHistory, syncer};
use crate::client::{Client, ClientError, LendClient, now_ms};
use crate::history::{HistoryBackup, RecoveryKey, RecoveryStatus};

/// Looks in the history store for the backup that `key` opens, and changes
/// nothing. Show the user its date before [`restore_history`], because a store
/// can hand out an old backup.
pub fn find_history_backup<L: LendClient>(
    client: &mut L,
    key: &RecoveryKey,
) -> Result<HistoryBackup, L::Error> {
    let stored = client.step(|client| client.history_store())?;
    syncer(&mut LentHistory(client), &stored).find_backup(key, now_ms())
}

/// Takes a user's old messages from the history store, on a device that has
/// only `key`. Call [`sync_history`](crate::client::sync_history) next, until it has
/// no more. This device then backs up under the same recovery key.
///
/// It brings history and nothing else: no identity, no chat this device can
/// send in, and no trust in a contact.
pub fn restore_history<L: LendClient>(
    client: &mut L,
    key: &RecoveryKey,
) -> Result<HistoryBackup, L::Error> {
    let stored = client.step(|client| client.history_store())?;
    syncer(&mut LentHistory(client), &stored).restore_backup(key, now_ms())
}

impl Client {
    /// Makes a recovery key. Show [`RecoveryKey::to_text`] to the user once,
    /// have them write it down and type it back, and give that to
    /// [`Client::confirm_recovery_key`]. Until then the key is not in use, and
    /// an earlier one stays in use. The client does not keep it, so it cannot
    /// show it again.
    pub fn create_recovery_key(&mut self) -> Result<RecoveryKey, ClientError> {
        self.history_store()?;
        Ok(self.stored_history()?.create_recovery_key(now_ms())?)
    }

    /// Puts the new recovery key into use. The next
    /// [`sync_history`](crate::client::sync_history) backs up under it. If it replaces
    /// a key, that sync also closes the old one, and what is sealed from then
    /// on uses a history key the old one never opens.
    pub fn confirm_recovery_key(&mut self, typed: &RecoveryKey) -> Result<(), ClientError> {
        let (keys, _) = self.history_store()?;
        Ok(self
            .stored_history()?
            .confirm_recovery_key(typed, keys.is_some(), now_ms())?)
    }

    /// Stops using a recovery key. The next [`sync_history`](crate::client::sync_history)
    /// deletes what was sealed to it. With
    /// [`HistoryOption::Backup`](crate::history::HistoryOption::Backup) that
    /// sync also empties the store, because nothing else could read it.
    pub fn turn_off_recovery(&mut self) -> Result<(), ClientError> {
        let (keys, _) = self.history_store()?;
        Ok(self
            .stored_history()?
            .turn_off_recovery(keys.is_some(), now_ms())?)
    }

    pub fn recovery_status(&self) -> Result<RecoveryStatus, ClientError> {
        self.history_store()?;
        Ok(self.stored_history()?.recovery_status()?)
    }
}

// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Old messages for a user who lost every device, with a key they wrote down.

use pigeon_client::client::{self, ClientError};
use pigeon_client::history::{self, RecoveryKey};
use zeroize::Zeroizing;

use crate::sdk::{MessagingClient, MessagingError};

/// Whether a recovery key brings back what this device writes.
#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct RecoveryStatus {
    pub phase: RecoveryPhase,
    /// When the recovery key in use was made. Another device may have made it.
    pub made_at_ms: Option<i64>,
    /// Up to when this device backed up everything it holds.
    pub backed_up_at_ms: Option<i64>,
    /// A new key was shown and never confirmed, so it is not in use. Make
    /// another one, because it cannot be shown again.
    pub awaits_confirmation: bool,
    /// The store has not heard of the last change yet. Until `sync_history`
    /// succeeds, a replaced key still works, and a backup that was turned off
    /// is still there.
    pub needs_sync: bool,
}

#[derive(uniffi::Enum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecoveryPhase {
    Off,
    On,
    /// Another device made a new recovery key, so this device backs up nothing.
    /// Ask the user for the new key and call `restore_history`.
    ReplacedElsewhere {
        at_ms: i64,
    },
    /// Another device turned the backup off and deleted it.
    TurnedOffElsewhere {
        at_ms: i64,
    },
}

/// A backup that the user's recovery key opens.
#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct HistoryBackup {
    /// Up to when the last device had backed up everything. Show it to the
    /// user: a store can hand out an old backup. Absent when no device ever
    /// finished.
    pub backed_up_at_ms: Option<i64>,
}

#[uniffi::export]
impl MessagingClient {
    /// Makes a recovery key, 56 characters in groups of four. Show it once,
    /// have the user write it down and type it back, and pass what they typed
    /// to `confirm_recovery_key`. Until then it is not in use, and an earlier
    /// key stays in use. The client keeps no copy. Do not store, log, or send
    /// it: whoever has it and the store reads the user's history.
    pub fn create_recovery_key(&self) -> Result<String, MessagingError> {
        self.change(|client| Ok(client.create_recovery_key()?.to_text().to_string()))
    }

    /// Puts the key that was just shown into use. The next `sync_history` backs
    /// up under it, and closes the key it replaces.
    pub fn confirm_recovery_key(&self, typed: String) -> Result<(), MessagingError> {
        let key = parse(typed)?;
        self.change(|client| client.confirm_recovery_key(&key))
    }

    /// Stops the backup. The next `sync_history` deletes what the recovery key
    /// opens. After `use_backed_up_history` that is all of the store.
    pub fn turn_off_recovery(&self) -> Result<(), MessagingError> {
        self.change(|client| client.turn_off_recovery())
    }

    pub fn recovery_status(&self) -> Result<RecoveryStatus, MessagingError> {
        self.read(|client| Ok(client.recovery_status()?.into()))
    }

    /// Looks for the backup that `key` opens, and changes nothing. A typing
    /// mistake is `Invalid`, another key is `WrongRecoveryKey`, and a store
    /// without a backup is `Unknown`.
    pub async fn find_history_backup(&self, key: String) -> Result<HistoryBackup, MessagingError> {
        let key = parse(key)?;
        self.exchange(move |lent| client::find_history_backup(lent, &key))
            .await
            .map(Into::into)
    }

    /// Lets this device read the backup. Call `sync_history` next until `more`
    /// is false: it brings the messages, and then backs up here under the same
    /// key. It restores history and nothing else, and trusts no contact.
    pub async fn restore_history(&self, key: String) -> Result<HistoryBackup, MessagingError> {
        let key = parse(key)?;
        self.exchange(move |lent| client::restore_history(lent, &key))
            .await
            .map(Into::into)
    }
}

fn parse(typed: String) -> Result<RecoveryKey, MessagingError> {
    let typed = Zeroizing::new(typed);
    RecoveryKey::parse(&typed)
        .map_err(|error| ClientError::History(history::HistoryError::Recovery(error)).into())
}

impl From<history::RecoveryStatus> for RecoveryStatus {
    fn from(status: history::RecoveryStatus) -> Self {
        Self {
            phase: match status.phase {
                history::RecoveryPhase::Off => RecoveryPhase::Off,
                history::RecoveryPhase::On => RecoveryPhase::On,
                history::RecoveryPhase::ReplacedElsewhere { at_ms } => {
                    RecoveryPhase::ReplacedElsewhere { at_ms }
                }
                history::RecoveryPhase::TurnedOffElsewhere { at_ms } => {
                    RecoveryPhase::TurnedOffElsewhere { at_ms }
                }
            },
            made_at_ms: status.made_at_ms,
            backed_up_at_ms: status.backed_up_at_ms,
            awaits_confirmation: status.awaits_confirmation,
            needs_sync: status.needs_sync,
        }
    }
}

impl From<history::HistoryBackup> for HistoryBackup {
    fn from(backup: history::HistoryBackup) -> Self {
        Self {
            backed_up_at_ms: backup.backed_up_at_ms,
        }
    }
}

// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Receiving while iOS suspends the host app. The app registers its APNs
//! token and writes the wake directory; its notification service extension
//! drains the mailbox into the directory's spool with the root seed, never
//! the vault; the app applies the spool before it starts again.

use std::path::PathBuf;
use std::time::Duration;

use pigeon_client::relay::{drain_to_spool, PushToken};
use pigeon_client::wake::{WakeDir, WakeSettings};
use zeroize::Zeroizing;

use super::{exclude_from_backup, relay_tls, MessagingClient, MessagingError};

/// What one drain without the vault moved into the spool.
#[derive(Debug, PartialEq, Eq, uniffi::Record)]
pub struct WakeDrain {
    /// Envelopes stored in the spool and acked to their relay.
    pub spooled: u32,
    /// Relays that did not authenticate the mailbox in time.
    pub unreachable: Vec<String>,
}

/// What `receive_spooled` did with the spool.
#[derive(Debug, PartialEq, Eq, uniffi::Record)]
pub struct SpoolDrain {
    /// Entries applied and deleted.
    pub applied: u32,
    /// Entries the core could not take now; the next call tries them again.
    pub kept: u32,
}

#[uniffi::export]
impl MessagingClient {
    /// Sets the APNs device token (hex) that this user's own relays wake, or
    /// clears it. The client keeps it across launches, and tells each relay to
    /// forget the one before, also one it cannot reach until later. A started
    /// client reconnects so each relay gets it. Write the wake settings again
    /// afterwards.
    pub fn set_push_token(&self, token: Option<String>) -> Result<(), MessagingError> {
        let token = token
            .map(|hex| PushToken::parse(&hex))
            .transpose()
            .map_err(|error| MessagingError::Invalid {
                message: error.to_string(),
            })?;
        self.change(|client| client.set_push_token(token))?;
        self.restart()
    }

    /// Writes `wake.json` in `dir`: this user's relays, the push token, and
    /// the relay CA, so a drain without the vault knows where to go. Call it
    /// again after `set_relays` or `set_push_token`. It also keeps `dir` out
    /// of device backups.
    pub fn write_wake_settings(&self, dir: String) -> Result<(), MessagingError> {
        let settings =
            self.read(|client| Ok(WakeSettings::of(client, self.relay_ca_file.clone())))?;
        let dir = PathBuf::from(dir);
        WakeDir::new(dir.clone()).save(&settings).map_err(storage)?;
        exclude_from_backup(&dir)
    }

    /// The 32-byte root seed, only for the platform key store a drain reads
    /// it from. Whoever holds it can empty the mailbox and sign as this user.
    pub fn root_seed(&self) -> Result<Vec<u8>, MessagingError> {
        self.read(|client| Ok(client.root_seed()?.to_vec()))
    }

    /// Applies what drains left in `dir`'s spool, oldest first, and deletes
    /// each entry the core consumed. Call it before `start`. Its messages
    /// reach the host through `next_event` like any other.
    pub fn receive_spooled(&self, dir: String) -> Result<SpoolDrain, MessagingError> {
        let spool = WakeDir::new(PathBuf::from(dir)).spool();
        let applied = self.change(|client| client.receive_spool(&spool))?;
        Ok(SpoolDrain {
            applied: applied.applied,
            kept: applied.kept,
        })
    }
}

/// Drains this user's relays into `dir`'s spool for at most `budget_ms`,
/// with the root seed and the settings `write_wake_settings` left there. It
/// opens no vault, so a notification service extension can run it while the
/// app is suspended. Blocks. `None` when `dir` holds no settings.
#[uniffi::export]
pub fn drain_mailbox_to_spool(
    root_seed: Vec<u8>,
    dir: String,
    budget_ms: u32,
) -> Result<Option<WakeDrain>, MessagingError> {
    let root_seed = Zeroizing::new(root_seed);
    let seed: Zeroizing<[u8; 32]> = Zeroizing::new(root_seed.as_slice().try_into().map_err(
        |_| MessagingError::Invalid {
            message: format!(
                "the root seed must be 32 bytes, not {}; store what root_seed returned",
                root_seed.len()
            ),
        },
    )?);
    let wake = WakeDir::new(PathBuf::from(dir));
    let Some(settings) = wake.load().map_err(storage)? else {
        return Ok(None);
    };
    let tls = relay_tls(settings.relay_ca_file.as_deref())?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| MessagingError::Relay {
            message: format!("could not start the drain runtime: {error}"),
        })?;
    let report = runtime.block_on(async {
        let deadline = tokio::time::Instant::now() + Duration::from_millis(budget_ms.into());
        drain_to_spool(&seed, &settings, &wake.spool(), tls, deadline).await
    });
    // Dropping the runtime would wait for a certificate check still under way,
    // and the budget is spent.
    runtime.shutdown_background();
    Ok(Some(WakeDrain {
        spooled: report.spooled,
        unreachable: report.unreachable,
    }))
}

fn storage(error: std::io::Error) -> MessagingError {
    MessagingError::Storage {
        message: error.to_string(),
    }
}

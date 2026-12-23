// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

/// A [`HistoryStore`](super) or [`HistoryKeys`](super) that could not do what
/// was asked. Nothing is lost: the entries wait on this device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HistoryStoreError {
    /// The store has no room, such as a full iCloud account.
    Full,
    /// The key store cannot be read now, as on a locked device.
    KeysUnavailable,
    /// Nobody is signed in to the store.
    SignedOut,
    /// The person deleted the history from the store by other means than this
    /// client, such as in their account's settings. Nothing is sent until
    /// [`restart_history_store`](crate::client::restart_history_store).
    Erased,
    /// The store asks for a pause.
    Busy {
        retry_after_ms: u64,
    },
    Unavailable(String),
}

impl std::fmt::Display for HistoryStoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Full => f.write_str("the history store is full; free some space and sync again"),
            Self::KeysUnavailable => {
                f.write_str("the history keys cannot be read now; unlock the device and sync again")
            }
            Self::SignedOut => {
                f.write_str("nobody is signed in to the history store; sign in and sync again")
            }
            Self::Erased => f.write_str(
                "the history was deleted from its store; ask the user before you restart it",
            ),
            Self::Busy { retry_after_ms } => write!(
                f,
                "the history store is busy; sync again in {} seconds",
                retry_after_ms.div_ceil(1000)
            ),
            Self::Unavailable(why) => write!(f, "the history store cannot be used now: {why}"),
        }
    }
}

impl std::error::Error for HistoryStoreError {}

#[derive(Debug)]
pub enum HistoryError {
    /// The database on this device failed.
    Storage(String),
    /// The database on this device does not open under this vault's key, or
    /// holds something no version of the client writes.
    Corrupt(&'static str),
    Store(HistoryStoreError),
    /// The store belongs to another account than the one this history was
    /// exchanged with. Nothing is read or sent until
    /// [`restart_history_store`](crate::client::restart_history_store).
    OtherOwner,
    /// The history on this device was written by a newer version.
    Newer,
    TooLarge,
    /// The system gave no random bytes.
    Entropy,
    /// History does not hold this message, or it has no such attachment.
    NotHeld,
    /// The attachment's bytes are not in the history of any device.
    MediaMissing,
    Io(std::io::Error),
}

impl std::fmt::Display for HistoryError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Storage(error) => write!(f, "message history storage failed: {error}"),
            Self::Corrupt(what) => write!(f, "message history is corrupt: {what}"),
            Self::Store(error) => write!(f, "{error}"),
            Self::OtherOwner => f.write_str(
                "the history store now belongs to another account; ask the user before you \
                 restart it with this one",
            ),
            Self::Newer => f.write_str(
                "a newer version of this app wrote the message history; update the app to open it",
            ),
            Self::TooLarge => f.write_str("that is too large for one history entry"),
            Self::Entropy => f.write_str("the system gave no random bytes; try again"),
            Self::NotHeld => f.write_str("history does not hold that message or attachment"),
            Self::MediaMissing => {
                f.write_str("history holds no copy of this attachment; fetch it from its relay")
            }
            Self::Io(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for HistoryError {}

impl From<HistoryStoreError> for HistoryError {
    fn from(error: HistoryStoreError) -> Self {
        Self::Store(error)
    }
}

impl From<std::io::Error> for HistoryError {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}

#[cfg(feature = "history")]
impl From<rusqlite::Error> for HistoryError {
    fn from(error: rusqlite::Error) -> Self {
        Self::Storage(error.to_string())
    }
}

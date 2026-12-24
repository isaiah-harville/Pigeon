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

/// What is wrong with a recovery key someone typed, or with the backup it is
/// for. Nothing was changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecoveryError {
    WrongLength {
        characters: usize,
    },
    /// A recovery key never has this character. Groups count from one.
    WrongCharacter {
        character: char,
        group: usize,
    },
    /// The check characters do not fit the rest.
    Mistyped,
    NothingToConfirm,
    /// It is a recovery key, but not the one that was just shown.
    NotTheNewKey,
    NoBackup,
    /// This device backs up under another recovery key. Turn that backup off
    /// first.
    OtherKeyInUse,
    /// The store holds a backup that another recovery key opens.
    WrongKey,
    /// A newer recovery key took the place of this one.
    Replaced {
        at_ms: i64,
    },
    TurnedOff {
        at_ms: i64,
    },
    /// The store has a backup for this key that does not open. Someone changed
    /// it.
    Damaged,
}

impl std::fmt::Display for RecoveryError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::WrongLength { characters } => write!(
                f,
                "a recovery key has 56 characters, and this has {characters}; compare it with \
                 what you wrote down"
            ),
            Self::WrongCharacter { character, group } => write!(
                f,
                "a recovery key never has \"{character}\"; check group {group}"
            ),
            Self::Mistyped => f.write_str(
                "a character of the recovery key is wrong; compare it with what you wrote down",
            ),
            Self::NothingToConfirm => {
                f.write_str("no new recovery key was shown; create one first")
            }
            Self::NotTheNewKey => {
                f.write_str("that is not the recovery key that was just shown; type the new one")
            }
            Self::OtherKeyInUse => f.write_str(
                "this device backs up under another recovery key; turn that backup off and sync first",
            ),
            Self::NoBackup => f.write_str("the history store holds no backup"),
            Self::WrongKey => {
                f.write_str("that recovery key does not open this backup; try another one")
            }
            Self::Replaced { .. } => {
                f.write_str("that recovery key was replaced; use the newer one")
            }
            Self::TurnedOff { .. } => {
                f.write_str("the backup for that recovery key was turned off and deleted")
            }
            Self::Damaged => {
                f.write_str("the backup for that recovery key is damaged and does not open")
            }
        }
    }
}

impl std::error::Error for RecoveryError {}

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
    Recovery(RecoveryError),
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
            Self::Recovery(error) => write!(f, "{error}"),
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

impl From<RecoveryError> for HistoryError {
    fn from(error: RecoveryError) -> Self {
        Self::Recovery(error)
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

// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Message history the client keeps for a host that asks for it
//! ([`HistoryOption`]), in one sealed format for every place it is stored
//! (`docs/design/multi-device-history.md`).
//!
//! History is a set of facts: a message, an edit, a deletion. Devices that
//! hold the same facts show the same history, whatever order the facts
//! arrived in, and a deletion always beats what it names. A fact leaves
//! memory only as a [`SealedEntry`]. The types that hold text implement no
//! serialization, so writing one to a database is a compile error:
//!
//! ```compile_fail,E0277
//! fn store(message: pigeon_client::history::HistoryMessage) -> String {
//!     serde_json::to_string(&message).unwrap()
//! }
//! ```

#[cfg(feature = "history")]
mod chats;
#[cfg(feature = "history")]
mod empty;
mod error;
#[cfg(feature = "history")]
mod fact;
#[cfg(feature = "history")]
pub(crate) mod handover;
#[cfg(feature = "history")]
mod import;
#[cfg(feature = "history")]
mod intake;
#[cfg(feature = "history")]
mod join;
#[cfg(feature = "history")]
mod key;
#[cfg(feature = "history")]
mod late;
#[cfg(feature = "history")]
mod ledger;
#[cfg(feature = "history")]
mod media;
#[cfg(feature = "history")]
mod merge;
#[cfg(feature = "history")]
mod notes;
#[cfg(feature = "history")]
mod people;
#[cfg(feature = "history")]
pub(crate) mod record;
#[cfg(feature = "history")]
mod recovery;
#[cfg(feature = "history")]
mod removals;
#[cfg(feature = "history")]
mod rows;
#[cfg(feature = "history")]
mod seal;
#[cfg(feature = "history")]
mod state;
#[cfg(feature = "history")]
mod store;
#[cfg(feature = "history")]
mod sync;
#[cfg(feature = "history")]
pub(crate) mod takeover;
#[cfg(all(test, feature = "history"))]
pub(crate) mod tests;
#[cfg(feature = "history")]
mod told;
#[cfg(feature = "history")]
mod view;
#[cfg(feature = "history")]
mod wire;

pub use error::{HistoryError, HistoryStoreError, RecoveryError};
#[cfg(feature = "history")]
pub(crate) use fact::{ContactFact, Content};
#[cfg(feature = "history")]
pub use fact::{Conversation, MessageRef, Reply};
#[cfg(feature = "history")]
pub use import::{HistoryImport, ImportedMessage};
#[cfg(feature = "history")]
pub use key::{HistoryKey, HistoryKeyId};
#[cfg(feature = "history")]
pub use ledger::History;
#[cfg(feature = "history")]
pub(crate) use ledger::UnfinishedSend;
#[cfg(feature = "history")]
pub use notes::HistoryNote;
#[cfg(feature = "history")]
pub(crate) use recovery::KeyRing;
#[cfg(feature = "history")]
pub use recovery::{
    HistoryBackup, RecoveryCopy, RecoveryKey, RecoveryPhase, RecoverySetup, RecoveryStatus,
};
#[cfg(feature = "history")]
pub use seal::{EntryName, SealedEntry};
#[cfg(feature = "history")]
pub use store::{Changes, HistoryKeys, HistoryOption, HistoryStore, MediaId};
#[cfg(feature = "history")]
pub use sync::HistorySync;
#[cfg(feature = "history")]
pub(crate) use sync::{Lend, Syncer};
#[cfg(feature = "history")]
pub use view::{
    HistoryBody, HistoryContact, HistoryMessage, HistoryOrigin, Position, Reaction, SearchPage,
};

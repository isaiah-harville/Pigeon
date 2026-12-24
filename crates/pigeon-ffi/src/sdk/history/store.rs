// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! The stores a host supplies, and what lets the client wait for them.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use pigeon_client::history::{
    self, Changes, EntryName, HistoryKey, HistoryKeyId, HistoryKeys, MediaId, RecoverySetup,
    SealedEntry,
};
use tokio::runtime::Handle;
use tokio::sync::{oneshot, watch};
use zeroize::Zeroizing;

/// How long the client waits for one answer. What the store had not finished
/// waits for the next sync.
const STORE_WAIT: Duration = Duration::from_secs(120);

/// Why a history store or a [`HistoryKeyStore`] could not do what was asked.
/// Nothing is lost: the entries wait on this device.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Error)]
pub enum HistoryStoreError {
    /// The store has no room.
    Full,
    /// The key store cannot be read now, as on a locked device.
    KeysUnavailable,
    /// Nobody is signed in to the store.
    SignedOut,
    /// The user deleted the history from the store, such as in the system's
    /// settings.
    Erased,
    /// The store asks for a pause.
    Busy {
        retry_after_ms: u64,
    },
    Unavailable {
        message: String,
    },
}

impl std::fmt::Display for HistoryStoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        history::HistoryStoreError::from(self.clone()).fmt(f)
    }
}

impl std::error::Error for HistoryStoreError {}

impl From<uniffi::UnexpectedUniFFICallbackError> for HistoryStoreError {
    fn from(error: uniffi::UnexpectedUniFFICallbackError) -> Self {
        Self::Unavailable {
            message: error.reason,
        }
    }
}

impl From<HistoryStoreError> for history::HistoryStoreError {
    fn from(error: HistoryStoreError) -> Self {
        match error {
            HistoryStoreError::Full => Self::Full,
            HistoryStoreError::KeysUnavailable => Self::KeysUnavailable,
            HistoryStoreError::SignedOut => Self::SignedOut,
            HistoryStoreError::Erased => Self::Erased,
            HistoryStoreError::Busy { retry_after_ms } => Self::Busy { retry_after_ms },
            HistoryStoreError::Unavailable { message } => Self::Unavailable(message),
        }
    }
}

/// One sealed entry. It shows its size to the next power of two, its name, and
/// which key opens it.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct HistoryEntry {
    /// 16 bytes that say nothing without the key.
    pub name: Vec<u8>,
    /// 16 random bytes.
    pub key_id: Vec<u8>,
    pub bytes: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct HistoryChanges {
    pub entries: Vec<HistoryEntry>,
    /// Where the next call continues. The client passes it back unread.
    pub cursor: Vec<u8>,
    /// Whether the next call has more to give now.
    pub more: bool,
}

/// One device's history keys, sealed to the user's recovery key. It shows when
/// it was written, and which copies belong to one recovery key.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct RecoveryCopy {
    /// 16 bytes.
    pub name: Vec<u8>,
    pub bytes: Vec<u8>,
}

/// Where the user's devices keep their history keys. **Whoever gets a key can
/// read the history sealed under it**, so only the user's own devices may read
/// this store. Keys are added and removed, never changed. What a device needs
/// to seal to a recovery key is one of them too.
///
/// The client calls it from a thread of its own, where it may block. It must
/// not call the client.
#[uniffi::export(with_foreign)]
pub trait HistoryKeyStore: Send + Sync {
    fn all_keys(&self) -> Result<Vec<Vec<u8>>, HistoryStoreError>;
    /// `id` is 16 bytes and no secret. Adding a key that is there does nothing.
    fn add_key(&self, id: Vec<u8>, key: Vec<u8>) -> Result<(), HistoryStoreError>;
    /// Removing a key that is not there does nothing.
    fn remove_key(&self, id: Vec<u8>) -> Result<(), HistoryStoreError>;
}

/// Serves the requests of a history store: a place that keeps sealed entries for
/// all of a user's devices. It sees no plaintext, and the client does not trust
/// it: what it changes does not open. In Swift, implement the package's
/// `HistoryStore` instead.
#[uniffi::export(with_foreign)]
pub trait HistoryStoreHandler: Send + Sync {
    /// Starts to serve `request` and returns at once. The client sends the next
    /// one after the answer to this one.
    fn begin(&self, request: Arc<HistoryStoreRequest>);
}

/// One thing the client asks of a history store. Give it one `answer`.
#[derive(uniffi::Object)]
pub struct HistoryStoreRequest {
    call: HistoryStoreCall,
    answer: Mutex<Option<oneshot::Sender<Result<HistoryStoreAnswer, HistoryStoreError>>>>,
    abandoned: watch::Receiver<()>,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum HistoryStoreCall {
    /// Name whose store this is, such as an account, the same way each time.
    /// When it changes, the client stops until `restart_history_store`.
    Owner,
    /// Make a store that reports `Erased` usable again, empty. Leave any other
    /// store as it is.
    Restore,
    /// File each entry under its name, replacing one already there. Answer once
    /// every one of them is stored.
    Put {
        entries: Vec<HistoryEntry>,
    },
    /// Delete the named entries. Ignore a name that is not there.
    Remove {
        names: Vec<Vec<u8>>,
    },
    /// Give what was put after the cursor `since`, or everything without one.
    /// An entry may be given again, in any order. Removals are not reported. A
    /// store that no longer knows `since` starts over.
    Changes {
        since: Option<Vec<u8>>,
    },
    /// File one sealed piece of an attachment, a little over 1 MiB at most.
    PutMedia {
        id: Vec<u8>,
        sealed: Vec<u8>,
    },
    Media {
        id: Vec<u8>,
    },
    RemoveMedia {
        ids: Vec<Vec<u8>>,
    },
    /// Delete every entry and all media, and leave the recovery copies.
    Clear,
    /// Give every recovery copy, all of them each time. The client asks this
    /// and the next two only when the user has a recovery key. Keep copies for
    /// as long as entries: without one, a recovery key opens nothing. A store
    /// without them fails with `Unavailable`.
    RecoveryCopies,
    /// File a copy under its name, replacing one already there.
    PutRecoveryCopy {
        copy: RecoveryCopy,
    },
    /// Delete the named copies. Ignore a name that is not there.
    RemoveRecoveryCopies {
        names: Vec<Vec<u8>>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum HistoryStoreAnswer {
    /// To every call that asks for nothing back.
    Done,
    Owner {
        owner: Vec<u8>,
    },
    Changes {
        changes: HistoryChanges,
    },
    /// Nothing when the store does not have it.
    Media {
        sealed: Option<Vec<u8>>,
    },
    RecoveryCopies {
        copies: Vec<RecoveryCopy>,
    },
}

#[uniffi::export]
impl HistoryStoreRequest {
    pub fn call(&self) -> HistoryStoreCall {
        self.call.clone()
    }

    /// Only the first answer counts, and none does once the client gave up.
    pub fn answer(&self, answer: HistoryStoreAnswer) {
        self.finish(Ok(answer));
    }

    pub fn fail(&self, error: HistoryStoreError) {
        self.finish(Err(error));
    }

    /// Waits until the client no longer waits, so the work can stop: it got its
    /// answer, two minutes went by, or it closed.
    pub async fn abandoned(&self) {
        let _ = self.abandoned.clone().changed().await;
    }
}

impl HistoryStoreRequest {
    fn finish(&self, answer: Result<HistoryStoreAnswer, HistoryStoreError>) {
        if let Some(waiting) = self.answer.lock().expect("answer lock").take() {
            let _ = waiting.send(answer);
        }
    }
}

/// Whether the client keeps message history by itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum HistoryOption {
    /// The host keeps its own history.
    Off,
    /// Sealed in the storage directory, and nowhere else.
    ThisDevice,
}

pub(super) struct ForeignKeys(pub(super) Arc<dyn HistoryKeyStore>);

impl ForeignKeys {
    fn read<T>(
        &self,
        read: impl Fn(&[u8]) -> Option<T>,
    ) -> Result<Vec<T>, history::HistoryStoreError> {
        let keys = self.0.all_keys()?.into_iter().map(Zeroizing::new);
        Ok(keys.filter_map(|key| read(&key)).collect())
    }
}

impl HistoryKeys for ForeignKeys {
    /// A key in a format this version does not know is as good as missing.
    fn all(&self) -> Result<Vec<HistoryKey>, history::HistoryStoreError> {
        self.read(HistoryKey::from_secret_bytes)
    }

    fn add(&self, key: &HistoryKey) -> Result<(), history::HistoryStoreError> {
        let secret = key.to_secret_bytes().to_vec();
        Ok(self.0.add_key(key.id().0.to_vec(), secret)?)
    }

    fn remove(&self, id: HistoryKeyId) -> Result<(), history::HistoryStoreError> {
        Ok(self.0.remove_key(id.0.to_vec())?)
    }

    fn recovery(&self) -> Result<Vec<RecoverySetup>, history::HistoryStoreError> {
        self.read(RecoverySetup::from_secret_bytes)
    }

    fn add_recovery(&self, setup: &RecoverySetup) -> Result<(), history::HistoryStoreError> {
        let secret = setup.to_secret_bytes().to_vec();
        Ok(self.0.add_key(setup.id().to_vec(), secret)?)
    }

    fn remove_recovery(&self, id: [u8; 16]) -> Result<(), history::HistoryStoreError> {
        Ok(self.0.remove_key(id.to_vec())?)
    }
}

/// Waits for the host's store on a thread that may block, until it answers,
/// takes too long, or the client closes.
pub(super) struct ForeignStore {
    pub(super) handler: Arc<dyn HistoryStoreHandler>,
    pub(super) runtime: Handle,
    pub(super) closing: watch::Receiver<bool>,
}

impl ForeignStore {
    fn ask(
        &self,
        call: HistoryStoreCall,
    ) -> Result<HistoryStoreAnswer, history::HistoryStoreError> {
        let (answer, answered) = oneshot::channel();
        let (_waiting, abandoned) = watch::channel(());
        self.handler.begin(Arc::new(HistoryStoreRequest {
            call,
            answer: Mutex::new(Some(answer)),
            abandoned,
        }));
        let mut closing = self.closing.clone();
        self.runtime.block_on(async {
            tokio::select! {
                biased;
                _ = closing.wait_for(|closing| *closing) => {
                    Err(unavailable("the client was closed"))
                }
                answer = tokio::time::timeout(STORE_WAIT, answered) => match answer {
                    Ok(Ok(answer)) => answer.map_err(Into::into),
                    Ok(Err(_)) => Err(unavailable("it gave no answer")),
                    Err(_) => Err(unavailable("it did not answer in time")),
                },
            }
        })
    }

    fn run(&self, call: HistoryStoreCall) -> Result<(), history::HistoryStoreError> {
        match self.ask(call)? {
            HistoryStoreAnswer::Done => Ok(()),
            _ => Err(odd_answer()),
        }
    }
}

fn unavailable(why: &str) -> history::HistoryStoreError {
    history::HistoryStoreError::Unavailable(why.into())
}

fn odd_answer() -> history::HistoryStoreError {
    unavailable("its answer was to another question")
}

impl history::HistoryStore for ForeignStore {
    fn owner(&self) -> Result<Vec<u8>, history::HistoryStoreError> {
        match self.ask(HistoryStoreCall::Owner)? {
            HistoryStoreAnswer::Owner { owner } => Ok(owner),
            _ => Err(odd_answer()),
        }
    }

    fn restore(&self) -> Result<(), history::HistoryStoreError> {
        self.run(HistoryStoreCall::Restore)
    }

    fn put(&self, entries: &[SealedEntry]) -> Result<(), history::HistoryStoreError> {
        let entries = entries.iter().map(Into::into).collect();
        self.run(HistoryStoreCall::Put { entries })
    }

    fn remove(&self, names: &[EntryName]) -> Result<(), history::HistoryStoreError> {
        let names = names.iter().map(|name| name.0.to_vec()).collect();
        self.run(HistoryStoreCall::Remove { names })
    }

    fn changes(&self, since: Option<&[u8]>) -> Result<Changes, history::HistoryStoreError> {
        let since = since.map(<[u8]>::to_vec);
        match self.ask(HistoryStoreCall::Changes { since })? {
            HistoryStoreAnswer::Changes { changes } => Ok(Changes {
                entries: changes.entries.into_iter().filter_map(sealed).collect(),
                cursor: changes.cursor,
                more: changes.more,
            }),
            _ => Err(odd_answer()),
        }
    }

    fn put_media(&self, id: &MediaId, sealed: &[u8]) -> Result<(), history::HistoryStoreError> {
        let (id, sealed) = (id.to_vec(), sealed.to_vec());
        self.run(HistoryStoreCall::PutMedia { id, sealed })
    }

    fn media(&self, id: &MediaId) -> Result<Option<Vec<u8>>, history::HistoryStoreError> {
        match self.ask(HistoryStoreCall::Media { id: id.to_vec() })? {
            HistoryStoreAnswer::Media { sealed } => Ok(sealed),
            _ => Err(odd_answer()),
        }
    }

    fn remove_media(&self, ids: &[MediaId]) -> Result<(), history::HistoryStoreError> {
        let ids = ids.iter().map(|id| id.to_vec()).collect();
        self.run(HistoryStoreCall::RemoveMedia { ids })
    }

    fn clear(&self) -> Result<(), history::HistoryStoreError> {
        self.run(HistoryStoreCall::Clear)
    }

    fn recovery_copies(&self) -> Result<Vec<history::RecoveryCopy>, history::HistoryStoreError> {
        match self.ask(HistoryStoreCall::RecoveryCopies)? {
            HistoryStoreAnswer::RecoveryCopies { copies } => Ok(copies
                .into_iter()
                .filter_map(|copy| {
                    Some(history::RecoveryCopy {
                        name: copy.name.try_into().ok()?,
                        bytes: copy.bytes,
                    })
                })
                .collect()),
            _ => Err(odd_answer()),
        }
    }

    fn put_recovery_copy(
        &self,
        copy: &history::RecoveryCopy,
    ) -> Result<(), history::HistoryStoreError> {
        let copy = RecoveryCopy {
            name: copy.name.to_vec(),
            bytes: copy.bytes.clone(),
        };
        self.run(HistoryStoreCall::PutRecoveryCopy { copy })
    }

    fn remove_recovery_copies(&self, names: &[[u8; 16]]) -> Result<(), history::HistoryStoreError> {
        let names = names.iter().map(|name| name.to_vec()).collect();
        self.run(HistoryStoreCall::RemoveRecoveryCopies { names })
    }
}

impl From<&SealedEntry> for HistoryEntry {
    fn from(entry: &SealedEntry) -> Self {
        Self {
            name: entry.name.0.to_vec(),
            key_id: entry.key_id.0.to_vec(),
            bytes: entry.bytes.clone(),
        }
    }
}

/// `None` for something no client put there. It could not open anyway.
fn sealed(entry: HistoryEntry) -> Option<SealedEntry> {
    Some(SealedEntry {
        name: EntryName(entry.name.try_into().ok()?),
        key_id: HistoryKeyId(entry.key_id.try_into().ok()?),
        bytes: entry.bytes,
    })
}

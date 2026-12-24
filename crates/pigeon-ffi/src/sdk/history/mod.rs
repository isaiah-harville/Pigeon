// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Message history the client keeps, on this device and in a store the user's
//! other devices share.

mod approval;
mod import;
mod recovery;
mod store;
mod types;

use std::fs::File;
use std::future::Future;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use pigeon_client::client::{self, Client, ClientError, LendClient, now_ms};
use pigeon_client::history::{self, Conversation, History, MessageRef};
use tokio::sync::watch;

pub use approval::{ApprovalStatus, DeviceApproval, HistoryCode};
pub use import::{
    HistoryImport, HistoryNote, HistoryNoteRef, ImportedMessage, erase_message_history,
};
pub use recovery::{HistoryBackup, RecoveryPhase, RecoveryStatus};
use store::{ForeignKeys, ForeignStore};
pub use store::{
    HistoryChanges, HistoryEntry, HistoryKeyStore, HistoryOption, HistoryStoreAnswer,
    HistoryStoreCall, HistoryStoreError, HistoryStoreHandler, HistoryStoreRequest, RecoveryCopy,
};
pub use types::{
    HistoryBody, HistoryContact, HistoryConversation, HistoryMessage, HistoryMessageRef,
    HistoryOrigin, HistoryPerson, HistoryReaction, HistoryReply, HistorySearchPage, HistorySync,
    HistorySyncState,
};
use types::{id32, position, stopped_by_store};

use super::{MessagingClient, MessagingError};

#[uniffi::export]
impl MessagingClient {
    /// Chooses whether the client keeps message history on this device only.
    /// Call this, `use_shared_history`, or `use_backed_up_history` each time you
    /// open the client, before you read events. Until then it keeps none. Choosing `Off` later stops
    /// recording and leaves what was kept.
    pub fn use_history(&self, option: HistoryOption) -> Result<(), MessagingError> {
        let option = match option {
            HistoryOption::Off => history::HistoryOption::None,
            HistoryOption::ThisDevice => history::HistoryOption::Local,
        };
        self.change(|client| client.use_history(option))
    }

    /// Keeps message history on this device, and sealed in a store for the
    /// user's other devices. `sync_history` moves entries both ways.
    pub fn use_shared_history(
        &self,
        keys: Arc<dyn HistoryKeyStore>,
        store: Arc<dyn HistoryStoreHandler>,
    ) -> Result<(), MessagingError> {
        let option = history::HistoryOption::Store {
            keys: Arc::new(ForeignKeys(keys)),
            store: self.foreign_store(store)?,
        };
        self.change(|client| client.use_history(option))
    }

    /// Keeps message history on this device, and a backup in a store that only
    /// a recovery key opens, for an app whose devices share no keys. Nothing
    /// is sent before `confirm_recovery_key` or `restore_history`.
    pub fn use_backed_up_history(
        &self,
        store: Arc<dyn HistoryStoreHandler>,
    ) -> Result<(), MessagingError> {
        let store = self.foreign_store(store)?;
        self.change(|client| client.use_history(history::HistoryOption::Backup { store }))
    }

    /// Every chat with something to show, the one with the newest message
    /// first.
    pub fn history_conversations(&self) -> Result<Vec<HistoryConversation>, MessagingError> {
        self.history(|history| {
            Ok(history
                .conversations()?
                .into_iter()
                .map(Into::into)
                .collect())
        })
    }

    /// The newest `limit` messages of a chat, oldest first, or the newest
    /// before the `position` of a message.
    #[uniffi::method(default(before = None, limit = 50))]
    pub fn history_messages(
        &self,
        conversation: HistoryConversation,
        before: Option<Vec<u8>>,
        limit: u32,
    ) -> Result<Vec<HistoryMessage>, MessagingError> {
        let (conversation, before) = (conversation.try_into()?, position(before)?);
        self.history(|history| {
            let messages = history.messages(&conversation, before, limit as usize)?;
            Ok(messages.into_iter().map(Into::into).collect())
        })
    }

    /// One message, or nothing when history does not hold it.
    pub fn history_message(
        &self,
        message: HistoryMessageRef,
    ) -> Result<Option<HistoryMessage>, MessagingError> {
        let message = message.try_into()?;
        self.history(|history| Ok(history.message(&message)?.map(Into::into)))
    }

    /// Messages whose text or attachment names contain `query`, without regard
    /// to case, in one chat or in all. One call opens a bounded number of
    /// messages, so it can find none and still return a `next`.
    #[uniffi::method(default(conversation = None, before = None, limit = 50))]
    pub fn search_history(
        &self,
        query: String,
        conversation: Option<HistoryConversation>,
        before: Option<Vec<u8>>,
        limit: u32,
    ) -> Result<HistorySearchPage, MessagingError> {
        let conversation: Option<Conversation> = conversation.map(TryInto::try_into).transpose()?;
        let before = position(before)?;
        self.history(|history| {
            let page = history.search(&query, conversation.as_ref(), before, limit as usize)?;
            Ok(page.into())
        })
    }

    /// The time up to which this user has read the chat, on any device.
    pub fn history_read_up_to_ms(
        &self,
        conversation: HistoryConversation,
    ) -> Result<Option<i64>, MessagingError> {
        let conversation = conversation.try_into()?;
        self.history(|history| history.read_up_to_ms(&conversation))
    }

    /// The last name history knows for a group, also one this user left.
    pub fn history_group_name(&self, group_id: String) -> Result<Option<String>, MessagingError> {
        let group = id32(&group_id, "group id")?;
        self.history(|history| history.group_name(&group))
    }

    /// Everyone the user's devices talked to or blocked. It adds no contact and
    /// blocks nobody on this device: you decide.
    pub fn history_contacts(&self) -> Result<Vec<HistoryContact>, MessagingError> {
        self.history(|history| Ok(history.contacts()?.into_iter().map(Into::into).collect()))
    }

    /// Deletes a message from this user's history on every device. The other
    /// side of the chat keeps it.
    pub fn delete_history_message(&self, message: HistoryMessageRef) -> Result<(), MessagingError> {
        let message = message.try_into()?;
        self.history_mut(|history| history.delete_for_me(&message))
    }

    /// Deletes every message the chat shows on this device, on all of this
    /// user's devices.
    pub fn clear_history(&self, conversation: HistoryConversation) -> Result<(), MessagingError> {
        let conversation = conversation.try_into()?;
        self.history_mut(|history| history.clear(&conversation))
    }

    /// Deletes all history here. The next `sync_history` empties the store and
    /// replaces the history key, and the user's other devices follow.
    pub fn delete_all_history(&self) -> Result<(), MessagingError> {
        self.history_mut(|history| history.delete_all(now_ms()))
    }

    /// Takes in what the user's other devices put in the store, then sends
    /// what it lacks. Nothing runs it for you: call it after you open the
    /// client, when the store changed, and after you recorded something. What
    /// the store could not do is in the `state` of the result, not an error,
    /// and waits for the next call.
    pub async fn sync_history(&self) -> Result<HistorySync, MessagingError> {
        self.exchange(|client| match client::sync_history(client) {
            Ok(done) => Ok(done.into()),
            Err(Stopped::Client(ClientError::History(error))) if !client.is_closing() => {
                stopped_by_store(&error).ok_or_else(|| failed(error))
            }
            Err(error) => Err(error),
        })
        .await
    }

    /// Makes a new history key for every later entry, for when one of the
    /// user's devices is removed. That device keeps what it could already
    /// read, and gets the new key too while the key store still reaches it.
    pub async fn rotate_history_key(&self) -> Result<(), MessagingError> {
        self.exchange(|client| client::rotate_history_key(client).map(|_| ()))
            .await
    }

    /// Goes on with the store after `OtherAccount` or `Erased`. The next
    /// `sync_history` uploads everything this device holds, so ask the user
    /// first.
    pub async fn restart_history_store(&self) -> Result<(), MessagingError> {
        self.exchange(client::restart_history_store).await
    }

    /// Deletes everything in the store, for all of the user's devices, and turns
    /// off their recovery key. Every device keeps the history it holds. A file
    /// that no device had fetched is gone. Call `use_history` with `ThisDevice`
    /// right after, because the next `sync_history` sends the store everything
    /// again. If this fails, part of the store may be left, so call it again.
    pub async fn empty_history_store(&self) -> Result<(), MessagingError> {
        self.exchange(client::empty_history_store).await
    }

    /// Keeps a copy of attachment `index` of a message, read from the file at
    /// `path`, for as long as history keeps the message. A relay deletes its
    /// own copy after 30 days.
    pub async fn keep_history_attachment(
        &self,
        message: HistoryMessageRef,
        index: u32,
        path: String,
    ) -> Result<(), MessagingError> {
        let message: MessageRef = message.try_into()?;
        self.exchange(move |client| {
            let mut file = File::open(path).map_err(|error| failed(error.into()))?;
            client.step(|client| {
                let history = client.history_mut().ok_or(OFF)?;
                Ok(history.keep_attachment(&message, index as usize, &mut file)?)
            })
        })
        .await
    }

    /// Writes history's copy of an attachment to `path`, replacing a file
    /// there. It gets what this device lacks from the store. `path` is
    /// complete or untouched.
    pub async fn fetch_history_attachment(
        &self,
        message: HistoryMessageRef,
        index: u32,
        path: String,
    ) -> Result<(), MessagingError> {
        let message: MessageRef = message.try_into()?;
        let index = index as usize;
        self.exchange(move |client| {
            client::fetch_history_attachment(client, &message, index)?;
            client.step(|client| {
                let history = client.history().ok_or(OFF)?;
                Ok(history.write_attachment(&message, index, &PathBuf::from(path))?)
            })
        })
        .await
    }
}

const OFF: ClientError = ClientError::NotAllowed(
    "this client keeps no history; choose to with `use_history` each time you open it",
);

/// The exchanges with the history store, which wait for it without holding the
/// client.
pub(super) struct Exchange {
    closing: watch::Sender<bool>,
    /// Held by the one that runs, on whatever thread it waits.
    turn: Arc<tokio::sync::Mutex<()>>,
}

impl Default for Exchange {
    fn default() -> Self {
        Self {
            closing: watch::channel(false).0,
            turn: Arc::default(),
        }
    }
}

impl Exchange {
    /// Makes the one that runs stop at its next step.
    pub(super) fn close(&self) {
        self.closing.send_replace(true);
    }

    /// Ends once none runs. Nothing may start another one by then.
    pub(super) fn ended(&self) -> impl Future<Output = ()> + Send + 'static {
        let turn = self.turn.clone();
        async move { drop(turn.lock().await) }
    }
}

enum Stopped {
    Closed,
    Client(ClientError),
}

impl From<ClientError> for Stopped {
    fn from(error: ClientError) -> Self {
        Self::Client(error)
    }
}

impl From<Stopped> for MessagingError {
    fn from(stopped: Stopped) -> Self {
        match stopped {
            Stopped::Closed => Self::Closed,
            Stopped::Client(error) => error.into(),
        }
    }
}

fn failed(error: history::HistoryError) -> Stopped {
    ClientError::from(error).into()
}

struct SharedClient {
    client: Arc<Mutex<Client>>,
    closing: watch::Receiver<bool>,
}

impl SharedClient {
    fn is_closing(&self) -> bool {
        *self.closing.borrow()
    }
}

impl LendClient for SharedClient {
    type Error = Stopped;

    fn step<T>(
        &mut self,
        step: impl FnOnce(&mut Client) -> Result<T, ClientError>,
    ) -> Result<T, Stopped> {
        if self.is_closing() {
            return Err(Stopped::Closed);
        }
        Ok(step(&mut self.client.lock().expect("client lock"))?)
    }
}

impl MessagingClient {
    fn foreign_store(
        &self,
        handler: Arc<dyn HistoryStoreHandler>,
    ) -> Result<Arc<ForeignStore>, MessagingError> {
        let mut relays = self.relays.lock().expect("relays lock");
        let runtime = self.with(|_| Ok(relays.runtime()?.handle().clone()))?;
        Ok(Arc::new(ForeignStore {
            handler,
            runtime,
            closing: self.exchange.closing.subscribe(),
        }))
    }

    fn history<T>(
        &self,
        query: impl FnOnce(&History) -> Result<T, history::HistoryError>,
    ) -> Result<T, MessagingError> {
        self.read(|client| Ok(query(client.history().ok_or(OFF)?)?))
    }

    fn history_mut<T>(
        &self,
        change: impl FnOnce(&mut History) -> Result<T, history::HistoryError>,
    ) -> Result<T, MessagingError> {
        self.with(|client| {
            let mut client = client.lock().expect("client lock");
            let history = client.history_mut().ok_or(OFF)?;
            Ok(change(history).map_err(ClientError::from)?)
        })
    }

    /// Runs `work` after any other exchange, on a thread that may block.
    async fn exchange<T: Send + 'static>(
        &self,
        work: impl FnOnce(&mut SharedClient) -> Result<T, Stopped> + Send + 'static,
    ) -> Result<T, MessagingError> {
        let client = self.with(|client| Ok(client.clone()))?;
        let turn = self.exchange.turn.clone();
        let closing = self.exchange.closing.subscribe();
        let done = self
            .on_runtime(async move {
                let turn = turn.lock_owned().await;
                tokio::task::spawn_blocking(move || {
                    let mut client = SharedClient { client, closing };
                    let done = match work(&mut client) {
                        Err(_) if client.is_closing() => Err(Stopped::Closed),
                        done => done,
                    };
                    drop(turn);
                    done
                })
                .await
            })
            .await?;
        match done {
            Ok(done) => Ok(done?),
            Err(ended) => match ended.try_into_panic() {
                Ok(panic) => std::panic::resume_unwind(panic),
                Err(_) => Err(MessagingError::Closed),
            },
        }
    }
}

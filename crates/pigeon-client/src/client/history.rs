// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Keeping the host's message history ([`crate::history`]). A message is in
//! history before the host is handed its event, and what this user sends is
//! noted before the core sends it, so a crash at any point loses nothing and
//! records nothing twice.

mod contacts;
mod recovery;

use std::sync::Arc;

use pigeon_core::{
    ClientCommand, GroupCiphertext, MemberId, MessageChange, PersonId, wire_proto as proto,
};
use prost::Message;

pub use recovery::{find_history_backup, restore_history};

use super::contact_steps::stopped_here;
use super::observed::{direct, group, observed, recipient, text};
use super::{Client, ClientError, now_ms};
use crate::history::record::{Author, Observed};
use crate::history::{
    Conversation, History, HistoryError, HistoryKeyId, HistoryKeys, HistoryOption, HistoryStore,
    HistorySync, KeyRing, Lend, MessageRef, Syncer, UnfinishedSend,
};

/// The history in use, and the store it is exchanged with.
pub(super) struct Kept {
    history: History,
    option: HistoryOption,
}

/// The keys the person's devices share, if they do, and the store.
pub(super) type Stored = (Option<Arc<dyn HistoryKeys>>, Arc<dyn HistoryStore>);

/// Lends the client for one short step at a time. The functions below wait for
/// a history store only between steps, so a slow store holds up no message. A
/// host that shares the client behind a lock takes the lock in `step`.
pub trait LendClient {
    type Error: From<ClientError>;

    fn step<T>(
        &mut self,
        step: impl FnOnce(&mut Client) -> Result<T, ClientError>,
    ) -> Result<T, Self::Error>;
}

impl LendClient for Client {
    type Error = ClientError;

    fn step<T>(
        &mut self,
        step: impl FnOnce(&mut Client) -> Result<T, ClientError>,
    ) -> Result<T, ClientError> {
        step(self)
    }
}

pub(super) struct LentHistory<'a, L>(pub(super) &'a mut L);

impl<L: LendClient> Lend for LentHistory<'_, L> {
    type Error = L::Error;

    fn step<T>(
        &mut self,
        step: impl FnOnce(&mut History) -> Result<T, HistoryError>,
    ) -> Result<T, L::Error> {
        self.0.step(|client| {
            let history = client.history_mut().ok_or(NO_STORE)?;
            Ok(step(history)?)
        })
    }

    fn failed(error: HistoryError) -> L::Error {
        ClientError::from(error).into()
    }
}

const NO_STORE: ClientError = ClientError::NotAllowed(
    "this client keeps no history in a store; choose one with `use_history`",
);

/// Exchanges sealed entries with the store of [`HistoryOption::Store`]: takes
/// what the person's other devices put there, then sends what it lacks. With
/// [`HistoryOption::Backup`] it only sends, apart from a restore. A host
/// calls it after it opens the client, when the store reports a change, and
/// after it recorded something. An error leaves every entry waiting for the
/// next call.
///
/// Run this and the other functions that take a [`LendClient`] one at a time.
pub fn sync_history<L: LendClient>(client: &mut L) -> Result<HistorySync, L::Error> {
    let stored = client.step(|client| {
        let stored = client.history_store()?;
        let contacts = client.contact_facts()?;
        let me = client.member_id();
        let history = client.history_mut().ok_or(NO_STORE)?;
        history.record_contacts(&me, contacts, now_ms())?;
        Ok(stored)
    })?;
    syncer(&mut LentHistory(client), &stored).sync(now_ms())
}

/// Makes a new history key for every later entry, for when one of the person's
/// devices is removed. It does not close what that device could already open,
/// nor help while the key store still reaches that device.
pub fn rotate_history_key<L: LendClient>(client: &mut L) -> Result<HistoryKeyId, L::Error> {
    let stored = client.step(|client| client.history_store())?;
    syncer(&mut LentHistory(client), &stored).rotate_key(now_ms())
}

/// Goes on with the history store after [`HistoryError::OtherOwner`] or
/// [`HistoryStoreError::Erased`](crate::history::HistoryStoreError::Erased).
/// The next sync sends it everything this device holds, so ask the user first.
/// Deletions that had not reached another account's store never do.
pub fn restart_history_store<L: LendClient>(client: &mut L) -> Result<(), L::Error> {
    let stored = client.step(|client| client.history_store())?;
    syncer(&mut LentHistory(client), &stored).restart()
}

/// Deletes everything in the store of [`HistoryOption::Store`], for all of the
/// person's devices, and turns off their recovery key. Every device keeps the
/// history it holds. An attachment that no device had fetched is gone.
///
/// Stop syncing first, on this device by choosing [`HistoryOption::Local`]
/// right after: the next sync sends the store everything again. Other devices
/// send only what they record from then on, until each stops too. After an
/// error, call it again, because part of the store may be left.
pub fn empty_history_store<L: LendClient>(client: &mut L) -> Result<(), L::Error> {
    let stored = client.step(|client| match client.history_store()? {
        (None, _) => Err(ClientError::NotAllowed(
            "only a recovery key opens this store; call `turn_off_recovery` and sync to empty it",
        )),
        stored => Ok(stored),
    })?;
    syncer(&mut LentHistory(client), &stored).empty_store(now_ms())
}

/// Brings history's copy of an attachment from the store, for
/// [`History::open_attachment`]. Does nothing when it is on this device.
pub fn fetch_history_attachment<L: LendClient>(
    client: &mut L,
    message: &MessageRef,
    index: usize,
) -> Result<(), L::Error> {
    let missing = LentHistory(client).step(|history| history.missing_media(message, index))?;
    if missing.is_empty() {
        return Ok(());
    }
    let stored = client.step(|client| client.history_store())?;
    syncer(&mut LentHistory(client), &stored).fetch_media(message, index, missing)
}

pub(super) fn syncer<'a, L: Lend>(lent: &'a mut L, (keys, store): &'a Stored) -> Syncer<'a, L> {
    Syncer {
        lent,
        keys: match keys {
            Some(keys) => KeyRing::Shared(&**keys),
            None => KeyRing::Own,
        },
        store: &**store,
    }
}

impl Client {
    /// Chooses whether the client keeps message history. A host calls it each
    /// time it opens the client, before it reads events. The default is
    /// [`HistoryOption::None`]: the host keeps its own, and nothing here is
    /// written. Choosing it later stops recording and leaves what was kept.
    pub fn use_history(&mut self, option: HistoryOption) -> Result<(), ClientError> {
        self.history = match option {
            HistoryOption::None => None,
            option => Some(Kept {
                history: History::open(&self.vault)?,
                option,
            }),
        };
        self.note_joined_contacts()?;
        match self.finish_sends() {
            Err(error) if error.needs_keys() => Ok(()),
            finished => finished,
        }
    }

    /// The history, or `None` when the client keeps none.
    pub fn history(&self) -> Option<&History> {
        self.history.as_ref().map(|kept| &kept.history)
    }

    pub fn history_mut(&mut self) -> Option<&mut History> {
        self.history.as_mut().map(|kept| &mut kept.history)
    }

    pub(super) fn history_store(&self) -> Result<Stored, ClientError> {
        match &self.history {
            Some(Kept {
                option: HistoryOption::Store { keys, store },
                ..
            }) => Ok((Some(keys.clone()), store.clone())),
            Some(Kept {
                option: HistoryOption::Backup { store },
                ..
            }) => Ok((None, store.clone())),
            _ => Err(NO_STORE),
        }
    }

    pub(super) fn stored_history(&self) -> Result<&History, ClientError> {
        self.history().ok_or(NO_STORE)
    }

    /// What history keeps of a core event. Nothing when it is off.
    pub(super) fn observe(&self, event: &proto::AppEvent) -> Vec<Observed> {
        match (&self.history, &event.body) {
            (Some(_), Some(body)) => observed(body, &self.members()).into_iter().collect(),
            _ => Vec::new(),
        }
    }

    /// Records what [`Client::observe`] read. The event was read since, so a
    /// 1:1 sender who could not be identified is in no contact list, and what
    /// they sent reaches neither the host nor history.
    pub(super) fn record(&mut self, mut observed: Vec<Observed>) -> Result<(), ClientError> {
        observed.retain(|observed| match observed.direct_sender() {
            Some(sender) => self.find_by_member(sender).is_some(),
            None => true,
        });
        match self.history_mut() {
            Some(history) => Ok(history.record(observed, None, now_ms())?),
            None => Ok(()),
        }
    }

    /// Runs a command that sends something history keeps. The command is noted
    /// first. If a crash comes before history has it, the same command runs
    /// again when history opens, and the core recognizes one it already ran.
    pub(super) fn execute_recorded(
        &mut self,
        command_id: String,
        body: proto::client_command::Body,
    ) -> Result<(), ClientError> {
        self.require_not_exported()?;
        if !self.keeps(&body)? {
            return self.execute_proto(command_id, body);
        }
        self.finish_sends()?;
        let command = proto::ClientCommand {
            version: pigeon_core::PROTOCOL_VERSION,
            command_id,
            body: Some(body),
        };
        let Some(history) = self.history() else {
            return Ok(());
        };
        let send = history.begin_send(&command.encode_to_vec())?;
        let finished = self.finish_send(send, &command);
        if let Err(error) = &finished {
            if error.needs_keys() || !stopped_here(error) {
                self.forget_send(send, error)?;
            }
        }
        finished
    }

    fn keeps(&self, body: &proto::client_command::Body) -> Result<bool, ClientError> {
        let Some(history) = self.history() else {
            return Ok(false);
        };
        Ok(match self.observe_sent("", body)? {
            Some(observed) => history.notes_send_of(&observed)?,
            None => false,
        })
    }

    fn finish_send(
        &mut self,
        send: i64,
        command: &proto::ClientCommand,
    ) -> Result<(), ClientError> {
        self.execute(ClientCommand::decode(&command.encode_to_vec())?)?;
        let observed = match &command.body {
            Some(body) => self.observe_sent(&command.command_id, body)?,
            None => None,
        };
        match self.history_mut() {
            Some(history) => {
                Ok(history.record(observed.into_iter().collect(), Some(send), now_ms())?)
            }
            None => Ok(()),
        }
    }

    /// Finishes the sends a crash or a failed write interrupted. One the core
    /// refuses was never sent, so it is dropped. An exported client sends
    /// nothing, so its notes wait for [`Client::cancel_export`].
    pub(super) fn finish_sends(&mut self) -> Result<(), ClientError> {
        if self.is_exported() {
            return Ok(());
        }
        let Some(history) = self.history() else {
            return Ok(());
        };
        for UnfinishedSend { id: send, command } in history.unfinished_sends()? {
            let command = proto::ClientCommand::decode(command.as_slice())
                .map_err(|_| pigeon_core::Error::Serialization)?;
            if let Err(error) = self.finish_send(send, &command) {
                if stopped_here(&error) || matches!(error, ClientError::History(_)) {
                    return Err(error);
                }
                self.forget_send(send, &error)?;
            }
        }
        Ok(())
    }

    /// Drops a send the core refused. One that only history failed to record
    /// did go out, so it stays noted.
    fn forget_send(&self, send: i64, refusal: &ClientError) -> Result<(), ClientError> {
        match self.history() {
            Some(history) if !matches!(refusal, ClientError::History(_)) => {
                Ok(history.cancel_send(send)?)
            }
            _ => Ok(()),
        }
    }

    fn observe_sent(
        &self,
        command_id: &str,
        body: &proto::client_command::Body,
    ) -> Result<Option<Observed>, ClientError> {
        use proto::client_command::Body;
        let me = self.me();
        let sent = |to, application: &Option<_>| direct(to, me, application.as_ref()?);
        Ok(match body {
            Body::SendDirectApplication(send) => {
                let recipient = MemberId::from_bytes(&send.recipient_member_id)?;
                sent(PersonId::Device(recipient), &send.application)
            }
            Body::SendToPerson(send) => recipient(send)?.and_then(|to| sent(to, &send.application)),
            Body::SendGroupEdit(edit) => group(&edit.group_id).map(|conversation| {
                let me = self.me_in(&conversation);
                let edit_id = self.group_change_id(command_id);
                Observed::Edit {
                    conversation,
                    by: me,
                    edit_id,
                    message_id: edit.target_message_id.clone(),
                    text: text(&edit.body),
                }
            }),
            Body::SendGroupDeletion(deletion) => {
                group(&deletion.group_id).map(|conversation| Observed::Deletion {
                    conversation,
                    by: self.me_in(&conversation),
                    message_id: deletion.target_message_id.clone(),
                })
            }
            _ => None,
        })
    }

    /// The id the core gave a group edit, by which the other members know it.
    fn group_change_id(&self, command_id: &str) -> String {
        self.snapshot()
            .ok()
            .into_iter()
            .flat_map(|snapshot| snapshot.pending_outbound)
            .find(|item| item.item_id == command_id)
            .and_then(|item| GroupCiphertext::decode(&item.payload).ok())
            .map_or_else(
                || command_id.to_owned(),
                |sent| hex::encode(sent.message_id().as_bytes()),
            )
    }

    /// Refuses a change to this user's message that the rules do not allow
    /// (ADR 0014). With history off, or for a message it does not hold, the
    /// host decides, as [`crate::change`] says.
    pub(super) fn check_own_direct_change(
        &self,
        person: &PersonId,
        message_id: &str,
        change: MessageChange,
    ) -> Result<(), ClientError> {
        self.check_own_change(&Conversation::Direct(*person), message_id, change)
    }

    pub(super) fn check_own_group_change(
        &self,
        group_id: &[u8],
        message_id: &str,
        change: MessageChange,
    ) -> Result<(), ClientError> {
        group(group_id).map_or(Ok(()), |group| {
            self.check_own_change(&group, message_id, change)
        })
    }

    fn check_own_change(
        &self,
        conversation: &Conversation,
        message_id: &str,
        change: MessageChange,
    ) -> Result<(), ClientError> {
        use pigeon_core::MessageChangeRefusal as Refusal;
        let Some(history) = self.history() else {
            return Ok(());
        };
        let me = self.me_in(conversation);
        match history.check_change(conversation, message_id, &me, change, now_ms())? {
            None | Some(Ok(())) => Ok(()),
            Some(Err(refusal)) => Err(ClientError::NotAllowed(match refusal {
                Refusal::NotOriginalSender => "you can change only your own messages",
                Refusal::WindowClosed => {
                    "it is too late to change that message; edits are allowed for 15 minutes and \
                     deletes for 24 hours"
                }
                Refusal::AlreadyDeleted => "that message was already deleted",
                Refusal::EmptyText => "message is empty",
            })),
        }
    }

    pub(super) fn note_direct_read(
        &mut self,
        person: &PersonId,
        message_ids: &[String],
    ) -> Result<(), ClientError> {
        let Some(history) = self.history() else {
            return Ok(());
        };
        let read = history.received(&Conversation::Direct(*person), message_ids)?;
        self.note_read(read.into_iter())
    }

    pub(super) fn note_group_read(
        &mut self,
        group_id: &[u8],
        messages: &[(String, String)],
    ) -> Result<(), ClientError> {
        let Ok(group) = <[u8; 32]>::try_from(group_id) else {
            return Ok(());
        };
        self.note_read(messages.iter().filter_map(|(sender, id)| {
            let sender = MemberId::from_bytes(&hex::decode(sender).ok()?).ok()?;
            Some(MessageRef::group(group, sender, id))
        }))
    }

    fn me(&self) -> Author {
        Author {
            device: self.member_id(),
            is_me: true,
            group_person: None,
        }
    }

    /// This user in `conversation`. A group of persons knows them as one.
    fn me_in(&self, conversation: &Conversation) -> Author {
        let person = match conversation {
            Conversation::Group(group) => self.own_group_person(group),
            Conversation::Direct(_) => None,
        };
        Author {
            group_person: person,
            ..self.me()
        }
    }

    fn note_read(&mut self, messages: impl Iterator<Item = MessageRef>) -> Result<(), ClientError> {
        match self.history_mut() {
            Some(history) => Ok(history.mark_read(messages)?),
            None => Ok(()),
        }
    }
}

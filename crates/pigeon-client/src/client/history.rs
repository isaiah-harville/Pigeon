// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Keeping the host's message history ([`crate::history`]). A message is in
//! history before the host is handed its event, and what this user sends is
//! noted before the core sends it, so a crash at any point loses nothing and
//! records nothing twice.

use std::sync::Arc;

use pigeon_core::{
    wire_proto as proto, ClientCommand, GroupCiphertext, MemberId, MessageChange, PersonId,
};
use prost::Message;

use super::contact_steps::stopped_here;
use super::observed::{direct, direct_conversation, group, observed, text};
use super::{now_ms, Client, ClientError};
use crate::directory::TrustLevel;
use crate::history::record::Observed;
use crate::history::{
    ContactFact, Conversation, History, HistoryError, HistoryKeyId, HistoryKeys, HistoryOption,
    HistoryStore, HistorySync, Lend, MessageRef, Syncer, UnfinishedSend,
};

/// The history in use, and the store it is exchanged with.
pub(super) struct Kept {
    history: History,
    option: HistoryOption,
}

type Stored = (Arc<dyn HistoryKeys>, Arc<dyn HistoryStore>);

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

struct LentHistory<'a, L>(&'a mut L);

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
/// what the person's other devices put there, then sends what it lacks. A host
/// calls it after it opens the client, when the store reports a change, and
/// after it recorded something. An error leaves every entry waiting for the
/// next call.
///
/// Run this and the other functions that take a [`LendClient`] one at a time.
pub fn sync_history<L: LendClient>(client: &mut L) -> Result<HistorySync, L::Error> {
    let (keys, store) = client.step(|client| {
        let stored = client.history_store()?;
        let contacts = client.contact_facts()?;
        let history = client.history_mut().ok_or(NO_STORE)?;
        history.record_contacts(contacts, now_ms())?;
        Ok(stored)
    })?;
    syncer(&mut LentHistory(client), &keys, &store).sync(now_ms())
}

/// Makes a new history key for every later entry, for when one of the person's
/// devices is removed. It does not close what that device could already open,
/// nor help while the key store still reaches that device.
pub fn rotate_history_key<L: LendClient>(client: &mut L) -> Result<HistoryKeyId, L::Error> {
    let (keys, store) = client.step(|client| client.history_store())?;
    syncer(&mut LentHistory(client), &keys, &store).rotate_key(now_ms())
}

/// Goes on with the history store after [`HistoryError::OtherOwner`] or
/// [`HistoryStoreError::Erased`](crate::history::HistoryStoreError::Erased).
/// The next sync sends it everything this device holds, so ask the user first.
/// Deletions that had not reached another account's store never do.
pub fn restart_history_store<L: LendClient>(client: &mut L) -> Result<(), L::Error> {
    let (keys, store) = client.step(|client| client.history_store())?;
    syncer(&mut LentHistory(client), &keys, &store).restart()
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
    let (keys, store) = client.step(|client| client.history_store())?;
    syncer(&mut LentHistory(client), &keys, &store).fetch_media(message, index, missing)
}

fn syncer<'a, L: Lend>(
    lent: &'a mut L,
    keys: &'a Arc<dyn HistoryKeys>,
    store: &'a Arc<dyn HistoryStore>,
) -> Syncer<'a, L> {
    Syncer {
        lent,
        keys: &**keys,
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
                history: History::open(&self.vault, self.member_id())?,
                option,
            }),
        };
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

    fn history_store(&self) -> Result<Stored, ClientError> {
        match &self.history {
            Some(Kept {
                option: HistoryOption::Store { keys, store },
                ..
            }) => Ok((keys.clone(), store.clone())),
            _ => Err(NO_STORE),
        }
    }

    // MARK: - Received

    /// What history keeps of a core event. Nothing when it is off.
    pub(super) fn observe(&self, event: &proto::AppEvent) -> Vec<Observed> {
        match (&self.history, &event.body) {
            (Some(_), Some(body)) => observed(body).into_iter().collect(),
            _ => Vec::new(),
        }
    }

    /// Records what [`Client::observe`] read. The event was read since, so a
    /// 1:1 sender who could not be identified is in no contact list, and what
    /// they sent reaches neither the host nor history.
    pub(super) fn record(&mut self, mut observed: Vec<Observed>) -> Result<(), ClientError> {
        observed.retain(|observed| match observed.direct_sender() {
            Some(sender) => *sender == self.member_id() || self.find_by_member(sender).is_some(),
            None => true,
        });
        match self.history_mut() {
            Some(history) => Ok(history.record(observed, None, now_ms())?),
            None => Ok(()),
        }
    }

    // MARK: - Sent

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
            // After a storage failure the core may have it, so it stays noted.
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
            // Not even noted as in progress.
            Some(Observed::Message { conversation, .. }) => !history.is_ephemeral(&conversation)?,
            observed => observed.is_some(),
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
        let me = self.member_id();
        Ok(match body {
            Body::SendDirectApplication(send) => {
                let recipient = MemberId::from_bytes(&send.recipient_member_id)?;
                send.application
                    .as_ref()
                    .and_then(|application| direct(recipient, me, application))
            }
            Body::SendGroupEdit(edit) => group(&edit.group_id).map(|conversation| {
                let edit_id = self.group_change_id(command_id);
                Observed::Edit {
                    conversation,
                    from: me,
                    edit_id,
                    message_id: edit.target_message_id.clone(),
                    text: text(&edit.body),
                }
            }),
            Body::SendGroupDeletion(deletion) => {
                group(&deletion.group_id).map(|conversation| Observed::Deletion {
                    conversation,
                    from: me,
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
        contact: MemberId,
        message_id: &str,
        change: MessageChange,
    ) -> Result<(), ClientError> {
        self.check_own_change(&direct_conversation(contact), message_id, change)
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
        let me = self.member_id();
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
        contact: MemberId,
        message_ids: &[String],
    ) -> Result<(), ClientError> {
        self.note_read(message_ids.iter().map(|id| MessageRef::direct(contact, id)))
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

    fn note_read(&mut self, messages: impl Iterator<Item = MessageRef>) -> Result<(), ClientError> {
        match self.history_mut() {
            Some(history) => Ok(history.mark_read(messages)?),
            None => Ok(()),
        }
    }

    // MARK: - Contacts

    /// This device's contacts as history writes them. A trust level above
    /// "vouched" stays on the device that earned it (ADR 0018).
    fn contact_facts(&self) -> Result<Vec<ContactFact>, ClientError> {
        let writer = self.member_id();
        let snapshot = self.snapshot()?;
        let mut facts = Vec::new();
        for contact in &self.directory.contacts {
            let member = contact.member()?;
            let mailbox = snapshot
                .pairwise_contacts
                .iter()
                .find(|state| state.member_id == member.as_bytes())
                .map(|state| state.mailbox_address.clone());
            let vouched = match &contact.trust {
                TrustLevel::DirectoryVouched { directory, account } => {
                    Some((directory.clone(), account.clone()))
                }
                _ => self
                    .directory
                    .accounts
                    .iter()
                    .find(|binding| binding.member.member_id == contact.member_id)
                    .map(|binding| (binding.directory.clone(), binding.account.clone())),
            };
            facts.push(ContactFact {
                person: PersonId::Device(member),
                writer,
                updated_at_ms: 0,
                name: contact.name.clone(),
                card: mailbox.map_or_else(Vec::new, |mailbox_address| {
                    proto::ContactCard {
                        version: pigeon_core::CONTACT_CARD_VERSION,
                        name: contact.name.clone(),
                        relay_urls: contact.relays.clone(),
                        member_id: member.as_bytes().to_vec(),
                        mailbox_address,
                    }
                    .encode_to_vec()
                }),
                blocked: false,
                vouched,
            });
        }
        for blocked in &self.directory.blocked {
            let member = hex::decode(&blocked.member_id).unwrap_or_default();
            facts.push(ContactFact {
                person: PersonId::Device(MemberId::from_bytes(&member)?),
                writer,
                updated_at_ms: 0,
                name: blocked.name.clone(),
                card: Vec::new(),
                blocked: true,
                vouched: None,
            });
        }
        Ok(facts)
    }
}

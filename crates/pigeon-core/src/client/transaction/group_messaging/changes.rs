// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Edits, deletions, read receipts, and typing in groups (ADR 0014). Each is
//! one MLS application message with no delivery ledger. The core does not
//! judge edits and deletions: the events name the authenticated sender, and
//! hosts check them against the original with `check_message_change`.

use crate::Error;
use crate::client::transaction::PigeonClient;
use crate::client::transaction::checkpoint::{
    decode_message_id, encode_message_id, find_open_group, find_stored_group, open_mls, save_mls,
};
use crate::client::{AppEvent, ClientOutput, OutboundItem};
use crate::group::{
    AcknowledgedMessage, AuthenticatedGroupMessage, GroupApplication, GroupCiphertext, GroupEngine,
    PigeonGroupPolicy,
};
use crate::identity::{IdentityPurpose, SecureIdentity, SigningPublicKey};
use crate::storage::{MlsScope, StateStore};
use crate::wire::{PROTOCOL_VERSION, proto};

impl<S: StateStore, I: SecureIdentity> PigeonClient<S, I> {
    /// Encrypts one `SendGroupEdit`, `SendGroupDeletion`,
    /// `SendGroupReadReceipts`, or `SendGroupTyping` and queues it for the
    /// group relay.
    pub(in crate::client::transaction) fn stage_send_group_change(
        &self,
        command_id: &str,
        body: &proto::client_command::Body,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
    ) -> Result<(), Error> {
        use proto::client_command::Body;
        let (group_id, application, delivery) = match body {
            Body::SendGroupEdit(edit) => (
                &edit.group_id,
                GroupApplication::edit(
                    decode_message_id(&edit.target_message_id)?,
                    edit.body.clone(),
                    edit.sender_timestamp_ms,
                ),
                proto::OutboundDelivery::Quiet,
            ),
            Body::SendGroupDeletion(deletion) => (
                &deletion.group_id,
                GroupApplication::deletion(
                    decode_message_id(&deletion.target_message_id)?,
                    deletion.sender_timestamp_ms,
                ),
                proto::OutboundDelivery::Quiet,
            ),
            Body::SendGroupReadReceipts(receipts) => (
                &receipts.group_id,
                GroupApplication::read_receipt(
                    receipts
                        .messages
                        .iter()
                        .map(|message| {
                            Ok(AcknowledgedMessage {
                                original_sender: SigningPublicKey::from_bytes(
                                    &message.original_sender_identity,
                                )?,
                                message_id: decode_message_id(&message.message_id)?,
                            })
                        })
                        .collect::<Result<_, Error>>()?,
                )?,
                proto::OutboundDelivery::Quiet,
            ),
            Body::SendGroupTyping(typing) => (
                &typing.group_id,
                GroupApplication::typing(typing.typing),
                proto::OutboundDelivery::Live,
            ),
            _ => return Err(Error::MalformedBundle),
        };
        self.queue_group_application(
            command_id,
            group_id,
            application,
            delivery,
            candidate,
            output,
        )?;
        Ok(())
    }

    /// Encrypts `application` for the group and queues it for the group relay.
    pub(in crate::client::transaction) fn queue_group_application(
        &self,
        command_id: &str,
        group_id: &[u8],
        application: GroupApplication,
        delivery: proto::OutboundDelivery,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
    ) -> Result<GroupCiphertext, Error> {
        let stored = find_open_group(candidate, group_id)?;
        self.queue_in_group(command_id, stored, application, delivery, candidate, output)
    }

    /// Queues a quiet message in a group, also after it upgraded.
    pub(in crate::client::transaction) fn queue_in_closed_group(
        &self,
        command_id: &str,
        group_id: &[u8],
        application: GroupApplication,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
    ) -> Result<(), Error> {
        let stored = find_stored_group(candidate, group_id)?;
        let quiet = proto::OutboundDelivery::Quiet;
        self.queue_in_group(command_id, stored, application, quiet, candidate, output)?;
        Ok(())
    }

    fn queue_in_group(
        &self,
        command_id: &str,
        stored: proto::StoredGroup,
        application: GroupApplication,
        delivery: proto::OutboundDelivery,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
    ) -> Result<GroupCiphertext, Error> {
        let policy = PigeonGroupPolicy::decode(&stored.policy)?;
        let mut mls_storage = open_mls(candidate, MlsScope::group(&stored.group_id))?;
        let mut engine = GroupEngine::restore(&mls_storage, policy, stored.epoch)?;
        let reads = self.reads_linked_groups(candidate)?;
        let ciphertext =
            engine.encrypt_application(&self.identity, &mut mls_storage, application, reads)?;
        save_mls(candidate, &mls_storage)?;
        output.outbound.push(OutboundItem {
            inner: proto::OutboundItem {
                item_id: command_id.to_owned(),
                kind: proto::OutboundKind::GroupMessage as i32,
                relay_url: stored.relay_url,
                destination: engine.policy().coordination_id().to_vec(),
                payload: ciphertext.encode(),
                delivery: delivery as i32,
                ..Default::default()
            },
        });
        Ok(ciphertext)
    }

    /// The event for a received edit, deletion, read receipt, or typing
    /// change. A read receipt yields an event for the messages the user sent
    /// from any device, and one of the user's own devices' for all it names. A
    /// user is not told that they type. `sender_person` is who the sender is a
    /// device of, if that is known.
    pub(super) fn group_change_event(
        &self,
        command_id: &str,
        received: &AuthenticatedGroupMessage,
        policy: &PigeonGroupPolicy,
        sender_person: Vec<u8>,
    ) -> Result<Option<AppEvent>, Error> {
        let local = self.identity.ensure_public_key(IdentityPurpose::Root)?;
        let own_person = policy.persons().and_then(|_| policy.person_of(local));
        let is_own = |member: SigningPublicKey| {
            member == local || own_person.is_some() && policy.person_of(member) == own_person
        };
        Ok(
            change_event(received, is_own, sender_person).map(|(suffix, body)| AppEvent {
                inner: proto::AppEvent {
                    version: PROTOCOL_VERSION,
                    event_id: format!("{command_id}:{suffix}"),
                    body: Some(body),
                },
            }),
        )
    }
}

fn change_event(
    received: &AuthenticatedGroupMessage,
    is_own: impl Fn(SigningPublicKey) -> bool,
    sender_person_id: Vec<u8>,
) -> Option<(&'static str, proto::app_event::Body)> {
    use proto::app_event::Body;
    let group_id = received.group_id().as_bytes().to_vec();
    let message_id = encode_message_id(received.message_id().as_bytes());
    let sender_identity = received.sender_identity().to_vec();
    let epoch = received.epoch();
    match received.application() {
        GroupApplication::Edit { target, body, .. } => Some((
            "edited",
            Body::GroupMessageEdited(proto::GroupMessageEdited {
                group_id,
                message_id,
                sender_identity,
                target_message_id: encode_message_id(target.as_bytes()),
                body: body.clone(),
                epoch,
                sender_person_id,
            }),
        )),
        GroupApplication::Deletion { target, .. } => Some((
            "deleted",
            Body::GroupMessageDeleted(proto::GroupMessageDeleted {
                group_id,
                message_id,
                sender_identity,
                target_message_id: encode_message_id(target.as_bytes()),
                epoch,
                sender_person_id,
            }),
        )),
        GroupApplication::ReadReceipt { messages } => {
            let is_own_reader = is_own(received.sender_identity());
            let message_ids: Vec<String> = messages
                .iter()
                .filter(|message| is_own_reader || is_own(message.original_sender))
                .map(|message| encode_message_id(message.message_id.as_bytes()))
                .collect();
            (!message_ids.is_empty()).then_some((
                "read",
                Body::GroupMessagesRead(proto::GroupMessagesRead {
                    group_id,
                    reader_identity: sender_identity,
                    message_ids,
                    epoch,
                    reader_person_id: sender_person_id,
                }),
            ))
        }
        GroupApplication::Typing { .. } if is_own(received.sender_identity()) => None,
        GroupApplication::Typing { typing } => Some((
            "typing",
            Body::GroupTypingChanged(proto::GroupTypingChanged {
                group_id,
                sender_identity,
                typing: *typing,
                sender_person_id,
            }),
        )),
        GroupApplication::Text { .. }
        | GroupApplication::Reaction { .. }
        | GroupApplication::Acknowledgement { .. }
        | GroupApplication::RecoveryControl { .. }
        | GroupApplication::DeviceRequest(_)
        | GroupApplication::DeviceWelcome(_)
        | GroupApplication::Upgrade(_) => None,
    }
}

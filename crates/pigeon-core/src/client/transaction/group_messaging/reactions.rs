// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

use crate::Error;
use crate::client::transaction::PigeonClient;
use crate::client::transaction::checkpoint::{
    decode_message_id, encode_message_id, find_open_group,
};
use crate::client::{AppEvent, ClientOutput};
use crate::group::GroupApplication;
use crate::identity::{IdentityPurpose, SecureIdentity};
use crate::storage::StateStore;
use crate::wire::{PROTOCOL_VERSION, proto};

impl<S: StateStore, I: SecureIdentity> PigeonClient<S, I> {
    /// Encrypts a reaction for the group and echoes it to this device as the
    /// same event other members receive, so hosts apply both one way.
    pub(in crate::client::transaction) fn stage_send_group_reaction(
        &self,
        command_id: &str,
        send: &proto::SendGroupReaction,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
    ) -> Result<(), Error> {
        let target = decode_message_id(&send.target_message_id)?;
        let sender = self.identity.ensure_public_key(IdentityPurpose::Root)?;
        let ciphertext = self.queue_group_application(
            command_id,
            &send.group_id,
            GroupApplication::reaction(target, send.reaction.clone(), send.sender_timestamp_ms),
            proto::OutboundDelivery::Unspecified,
            candidate,
            output,
        )?;
        let sender_person_id = self.shown_person(
            candidate,
            &find_open_group(candidate, &send.group_id)?,
            sender,
        )?;
        output.events.push(AppEvent {
            inner: proto::AppEvent {
                version: PROTOCOL_VERSION,
                event_id: format!("{command_id}:local"),
                body: Some(proto::app_event::Body::GroupReactionReceived(
                    proto::GroupReactionReceived {
                        group_id: send.group_id.clone(),
                        message_id: encode_message_id(ciphertext.message_id().as_bytes()),
                        sender_identity: sender.to_vec(),
                        target_message_id: send.target_message_id.clone(),
                        reaction: send.reaction.clone(),
                        epoch: ciphertext.epoch(),
                        sender_person_id,
                    },
                )),
            },
        });
        Ok(())
    }
}

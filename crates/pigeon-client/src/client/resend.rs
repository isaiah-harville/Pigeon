// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Sending a message again after a relay took it and its receipt never came.

use pigeon_core::{wire_proto as proto, ClientCommand, PersonId};

use super::send::{message_id as checked_id, retry_key, Attempt};
use super::{new_uuid, Client, ClientError, Draft, Recipient, Relationship};

impl Client {
    /// Sends `message_id` to `contact` again, when the relay may have lost it.
    /// The host passes what it recorded: the same `draft`, `reply_quote`, and
    /// time it was first sent. The contact keeps one copy and answers with
    /// another delivery receipt. A message the core still holds, for a relay or
    /// for a chat that has not opened, is only waiting, so it is not sent twice.
    /// Of someone's devices, each whose copy waits is left alone.
    pub fn resend(
        &mut self,
        to: &impl Recipient,
        message_id: &str,
        draft: &Draft,
        reply_quote: Option<&str>,
        sent_at_ms: i64,
    ) -> Result<(), ClientError> {
        let message_id = checked_id(Some(message_id))?;
        let target = self.target(to)?;
        self.outbox.sending_again(&message_id);
        let member = match target.to {
            PersonId::Device(member) => member,
            PersonId::Account(_) => {
                let command_id = format!("resend-direct:{}:{}", retry_key(&message_id), new_uuid());
                let attempt = Attempt::Again { command_id };
                return self.send_as(
                    &target,
                    draft,
                    reply_quote,
                    &message_id,
                    attempt,
                    sent_at_ms,
                );
            }
        };
        let snapshot = self.snapshot()?;
        if snapshot
            .pending_outbound
            .iter()
            .any(|item| item.item_id.eq_ignore_ascii_case(&message_id))
        {
            return Ok(());
        }
        let opened = snapshot
            .pairwise_contacts
            .iter()
            .any(|state| state.member_id == member.as_bytes() && state.established);
        // With no chat yet the core may hold the message for it, and knows it
        // by the first command's id.
        let command_id = if opened {
            // The core takes one introduction until the request is answered.
            // Setting the relationship again allows this one.
            if target.relationship == Relationship::OutgoingRequest {
                self.execute(ClientCommand::set_pairwise_relationship(
                    format!("reopen-request:{}", new_uuid()),
                    member,
                    proto::PairwiseRelationship::OutgoingRequest,
                )?)?;
            }
            format!("resend-direct:{}:{}", retry_key(&message_id), new_uuid())
        } else {
            retry_key(&message_id)
        };
        self.send_as(
            &target,
            draft,
            reply_quote,
            &message_id,
            Attempt::Again { command_id },
            sent_at_ms,
        )
    }
}

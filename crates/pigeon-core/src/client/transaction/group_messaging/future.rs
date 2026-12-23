// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Group messages for an epoch this client has not reached yet.

use prost::Message;

use crate::Error;
use crate::client::transaction::PigeonClient;
use crate::client::{ClientOutput, OutboundItem};
use crate::group::PigeonGroupPolicy;
use crate::identity::SecureIdentity;
use crate::storage::StateStore;
use crate::wire::{
    MAX_FUTURE_EPOCH_BUFFER_BYTES, MAX_FUTURE_EPOCH_MESSAGES, MAX_FUTURE_EPOCHS, PROTOCOL_VERSION,
    proto,
};

impl<S: StateStore, I: SecureIdentity> PigeonClient<S, I> {
    /// Keeps the message until its epoch, and asks the coordinator for the
    /// commits in between.
    pub(super) fn stage_future_group_message(
        &self,
        command_id: &str,
        inbound: &proto::ApplyInbound,
        stored: &proto::StoredGroup,
        ciphertext: &crate::GroupCiphertext,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
    ) -> Result<(), Error> {
        // The relay keeps what this client has not read, so the log waits there.
        if stored.held_commit.is_some() {
            return Err(Error::GroupHeld);
        }
        let gap = ciphertext
            .epoch()
            .checked_sub(stored.epoch)
            .ok_or(Error::Serialization)?;
        if gap > MAX_FUTURE_EPOCHS as u64 {
            return Err(Error::ResourceLimit("future group epoch gap"));
        }
        let buffered = || {
            candidate
                .buffered_group_messages
                .iter()
                .filter(|message| message.group_id == stored.group_id)
        };
        let buffered_bytes: usize = buffered().map(|message| message.ciphertext.len()).sum();
        if buffered().count() >= MAX_FUTURE_EPOCH_MESSAGES
            || buffered_bytes.saturating_add(inbound.payload.len()) > MAX_FUTURE_EPOCH_BUFFER_BYTES
        {
            return Err(Error::ResourceLimit("future-epoch group messages"));
        }
        candidate
            .buffered_group_messages
            .push(proto::BufferedGroupMessage {
                group_id: ciphertext.group_id().as_bytes().to_vec(),
                epoch: ciphertext.epoch(),
                message_id: ciphertext.message_id().as_bytes().to_vec(),
                ciphertext: inbound.payload.clone(),
            });
        let fetch = proto::GroupEpochFetch {
            version: PROTOCOL_VERSION,
            group_id: ciphertext.group_id().as_bytes().to_vec(),
            from_epoch: stored.epoch + 1,
            through_epoch: ciphertext.epoch(),
        }
        .encode_to_vec();
        let asked = candidate
            .pending_outbound
            .iter()
            .chain(output.outbound.iter().map(|item| &item.inner))
            .any(|item| {
                item.kind == proto::OutboundKind::GroupCoordinator as i32 && item.payload == fetch
            });
        if asked {
            return Ok(());
        }
        let policy = PigeonGroupPolicy::decode(&stored.policy)?;
        output.outbound.push(OutboundItem {
            inner: proto::OutboundItem {
                item_id: format!("{command_id}:fetch-epochs"),
                kind: proto::OutboundKind::GroupCoordinator as i32,
                relay_url: stored.relay_url.clone(),
                destination: policy.coordination_id().to_vec(),
                payload: fetch,
                ..Default::default()
            },
        });
        Ok(())
    }
}

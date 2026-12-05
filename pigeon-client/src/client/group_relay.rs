// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! What the group relay connections ask of the core, in the order the app's
//! `SessionManager` asks it: apply an entry before the relay cursor moves,
//! apply a coordinator receipt, acknowledge an item once the relay stored
//! it, and sign and confirm the relay's capability challenge inside the core.

use pigeon_core::{wire_proto as proto, ClientCommand, GroupId, Signature};
use prost::Message;
use sha2::{Digest, Sha256};

use super::{now_ms, Client, ClientError, Disposition};
use crate::group_relay::plan::{Pending, View};
use crate::group_relay::wire::Receipt;
use crate::route;

/// The longest command id the app sends; longer ones are hashed.
const MAX_COMMAND_ID_BYTES: usize = 128;

impl Client {
    /// The groups and the pending group relay items, routed.
    pub(crate) fn group_relay_view(&self) -> Result<View, ClientError> {
        let snapshot = self.snapshot()?;
        let pending = snapshot
            .pending_outbound
            .into_iter()
            .filter_map(|item| Pending::of(item.item_id.clone(), route::route(&item).ok()?))
            .collect();
        Ok(View {
            groups: snapshot.groups,
            pending,
        })
    }

    /// Applies one group log entry. An entry the core accepted or rejected
    /// is consumed; any core failure keeps the relay cursor where it is, so
    /// the entry is fetched again, as the app does.
    pub(crate) fn apply_group_entry(
        &mut self,
        coordination_id: &[u8; 32],
        sequence: u64,
        ciphertext: Vec<u8>,
    ) -> Disposition {
        let request_id = format!("relay-group-{}-{sequence}", hex::encode(coordination_id));
        let command = proto::ClientCommand {
            version: pigeon_core::PROTOCOL_VERSION,
            command_id: command_id("group-message", &request_id),
            body: Some(proto::client_command::Body::ApplyInbound(
                proto::ApplyInbound {
                    kind: proto::OutboundKind::GroupMessage as i32,
                    payload: ciphertext,
                    request_id,
                    now_ms: now_ms(),
                },
            )),
        };
        let applied = ClientCommand::decode(&command.encode_to_vec())
            .and_then(|command| self.core.execute(command));
        match applied {
            Ok(_) => Disposition::Consumed,
            Err(_) => Disposition::Retry,
        }
    }

    /// Applies one coordinator candidate with its receipt. The core checks
    /// the receipt's signature against the group's coordinator key and its
    /// link to the last receipt, refuses it if either fails, and merges the
    /// first candidate on each epoch in receipt order, so every member ends
    /// on the same commit. A signed but unusable candidate is consumed with a
    /// warning. A request id longer than the app's limit is hashed, as the
    /// app does.
    pub(crate) fn apply_coordinator_candidate(
        &mut self,
        receipt: &Receipt,
        candidate: Vec<u8>,
        request_id: &str,
    ) -> Result<(), ClientError> {
        let payload = proto::CoordinatorCandidate {
            receipt: Some(proto::CoordinatorReceipt {
                version: pigeon_core::PROTOCOL_VERSION,
                coordination_id: receipt.coordination_id.to_vec(),
                sequence: receipt.sequence,
                prior_receipt_hash: receipt.prior_receipt_hash.to_vec(),
                claimed_base_epoch: receipt.claimed_base_epoch,
                entry_hash: receipt.entry_hash.to_vec(),
                signature: receipt.signature.clone(),
            }),
            candidate,
        };
        let command_id = command_id("group-coordinator", request_id);
        self.execute_proto(
            command_id.clone(),
            proto::client_command::Body::ApplyInbound(proto::ApplyInbound {
                kind: proto::OutboundKind::GroupCoordinator as i32,
                payload: payload.encode_to_vec(),
                request_id: command_id,
                now_ms: now_ms(),
            }),
        )
    }

    /// The sequence of the last coordinator receipt the core applied for
    /// the group.
    pub(crate) fn coordinator_sequence(&self, group_id: [u8; 32]) -> Result<u64, ClientError> {
        self.snapshot()?
            .groups
            .into_iter()
            .find(|group| group.group_id == group_id)
            .map(|group| group.coordinator_sequence)
            .ok_or(ClientError::NotAllowed("this device is not in that group"))
    }

    /// The relay stored a group relay item: the core forgets it.
    pub(crate) fn group_item_delivered(&mut self, item_id: &str) -> Result<(), ClientError> {
        self.forget_outbound(item_id)
    }

    /// Signs the relay's capability challenge inside the core.
    pub(crate) fn sign_group_relay_challenge(
        &self,
        group_id: [u8; 32],
        nonce: [u8; 32],
    ) -> Result<Signature, ClientError> {
        Ok(self
            .core
            .sign_group_relay_challenge(GroupId::from_bytes(group_id), nonce)?)
    }

    /// Tells the core the relay accepted this capability.
    pub(crate) fn confirm_group_relay_authorization(
        &mut self,
        group_id: [u8; 32],
        capability_id: [u8; 32],
    ) -> Result<(), ClientError> {
        self.execute(ClientCommand::confirm_group_relay_authorization(
            command_id(
                "confirm-group-relay",
                &format!("{}:{}", hex::encode(group_id), hex::encode(capability_id)),
            ),
            GroupId::from_bytes(group_id),
            capability_id,
        )?)
    }
}

/// `prefix:key`, or `prefix:sha256-<hex of key>` when that would be longer
/// than the app's limit. Matches the app's `SessionManager.coreCommandID`, so
/// a retried step is the same command.
fn command_id(prefix: &str, key: &str) -> String {
    let id = format!("{prefix}:{key}");
    if id.len() <= MAX_COMMAND_ID_BYTES {
        id
    } else {
        format!(
            "{prefix}:sha256-{}",
            hex::encode(Sha256::digest(key.as_bytes()))
        )
    }
}

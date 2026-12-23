// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! What the group relay connections ask of the core, in the order the app's
//! `SessionManager` asks it: apply an entry before the relay cursor moves,
//! apply a coordinator receipt, acknowledge an item once the relay stored
//! it, and sign and confirm the relay's capability challenge inside the core.
//! A fetched Welcome drop is applied as the app's
//! `SessionManager.settleWelcomeFetch` does.

use pigeon_core::{ClientCommand, GroupId, Signature, wire_proto as proto};
use prost::Message;
use sha2::{Digest, Sha256};

use super::{Client, ClientError, Disposition, now_ms};
use crate::group_relay::plan::{Pending, View};
use crate::group_relay::wire::Receipt;
use crate::group_relay::{Fetch, Settled};
use crate::route;

/// The longest command id the app sends; longer ones are hashed.
const MAX_COMMAND_ID_BYTES: usize = 128;

/// What became of the next candidate of a coordinator page.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum NextCandidate {
    Applied,
    /// The core joined the group again and reads on after `at`.
    OrderRestarted {
        at: u64,
    },
}

impl Client {
    /// The groups and the pending group relay items, routed, and the Welcome
    /// drops to fetch. A group text the relay stored stays pending until the
    /// host acknowledges its `Sent` event, and is not appended again.
    pub(crate) fn group_relay_work(&mut self) -> Result<(View, Vec<Fetch>), ClientError> {
        let snapshot = self.snapshot()?;
        self.note_relays_of(&snapshot.groups)?;
        let mut groups = snapshot.groups;
        let waiting = self.waiting_groups(&groups).clone();
        groups.retain(|group| !waiting.contains(&group.coordination_id));
        let now = now_ms();
        for group in &mut groups {
            group
                .former_mailboxes
                .retain(|former| former.until_ms > now);
        }
        let mut pending: Vec<Pending> = Vec::new();
        let mut fetches = Vec::new();
        for item in snapshot.pending_outbound {
            if self.is_stored(&item.item_id) {
                continue;
            }
            let Ok(action) = route::route(&item) else {
                continue;
            };
            let delivery = item.delivery();
            if let Some(fetch) = Fetch::of(item.item_id.clone(), &action) {
                fetches.push(fetch);
            } else if let Some(group_item) = Pending::of(item.item_id, delivery, action) {
                pending.push(group_item);
            }
        }
        pending.retain(|item| !waiting.contains(item.coordination_id.as_slice()));
        let view = View { groups, pending };
        Ok((view, fetches))
    }

    /// Hands the core a fetched Welcome drop, or ends the fetch when the
    /// relay no longer has it. Bytes the core refuses, including bytes whose
    /// hash is not the one the locator notice names, can never join this
    /// device, so that fetch ends too; a local failure keeps it.
    pub(crate) fn settle_welcome_fetch(
        &mut self,
        item_id: &str,
        welcome: Option<Vec<u8>>,
    ) -> Settled {
        let Some(welcome) = welcome else {
            return match self.forget_outbound(item_id) {
                Ok(()) => Settled::Missing,
                Err(error) => Settled::Retry(error.to_string()),
            };
        };
        let request_id = command_id("welcome-drop", item_id);
        let applied = self.execute_proto(
            request_id.clone(),
            proto::client_command::Body::ApplyInbound(proto::ApplyInbound {
                kind: proto::OutboundKind::GroupWelcome as i32,
                payload: welcome,
                request_id,
                now_ms: now_ms(),
                former_mailbox: Vec::new(),
            }),
        );
        match applied {
            Ok(()) => Settled::Joined,
            Err(ClientError::Core(error)) if error.may_clear() => Settled::Retry(error.to_string()),
            Err(refused) => match self.forget_outbound(item_id) {
                Ok(()) => Settled::Refused(refused.to_string()),
                Err(error) => Settled::Retry(error.to_string()),
            },
        }
    }

    /// Applies one group log entry. `is_former` says that the connection read it
    /// from a mailbox the group left, also when the core has forgotten that one. An entry the core accepted or rejected
    /// is consumed; any core failure keeps the relay cursor where it is, so
    /// the entry is fetched again, as the app does.
    pub(crate) fn apply_group_entry(
        &mut self,
        coordination_id: &[u8; 32],
        is_former: bool,
        sequence: u64,
        ciphertext: Vec<u8>,
    ) -> Disposition {
        let request_id = format!("relay-group-{}-{sequence}", hex::encode(coordination_id));
        self.apply_group_message(coordination_id, is_former, request_id, ciphertext)
    }

    /// Applies a group `signal`. It has no sequence, so its request id is its
    /// ciphertext's digest; nothing on the relay waits for the outcome.
    pub(crate) fn apply_group_signal(
        &mut self,
        coordination_id: &[u8; 32],
        is_former: bool,
        ciphertext: Vec<u8>,
    ) -> Disposition {
        let request_id = signal_request_id(coordination_id, &ciphertext);
        self.apply_group_message(coordination_id, is_former, request_id, ciphertext)
    }

    fn apply_group_message(
        &mut self,
        coordination_id: &[u8; 32],
        is_former: bool,
        request_id: String,
        ciphertext: Vec<u8>,
    ) -> Disposition {
        let former_mailbox = match self.has_left_mailbox(coordination_id) {
            Ok(left) if left || is_former => coordination_id.to_vec(),
            Ok(_) => Vec::new(),
            Err(_) => return Disposition::Retry,
        };
        let command = proto::ClientCommand {
            version: pigeon_core::PROTOCOL_VERSION,
            command_id: command_id("group-message", &request_id),
            body: Some(proto::client_command::Body::ApplyInbound(
                proto::ApplyInbound {
                    kind: proto::OutboundKind::GroupMessage as i32,
                    payload: ciphertext,
                    request_id,
                    now_ms: now_ms(),
                    former_mailbox,
                },
            )),
        };
        let applied = ClientCommand::decode(&command.encode_to_vec())
            .map_err(ClientError::from)
            .and_then(|command| self.run(command));
        match applied {
            Ok(_) => {
                self.hasten_group_syncs();
                Disposition::Consumed
            }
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
        let applied = self.execute_proto(
            command_id.clone(),
            proto::client_command::Body::ApplyInbound(proto::ApplyInbound {
                kind: proto::OutboundKind::GroupCoordinator as i32,
                payload: payload.encode_to_vec(),
                request_id: command_id,
                now_ms: now_ms(),
                former_mailbox: Vec::new(),
            }),
        );
        self.refuse_held(&receipt.coordination_id)?;
        if self.misses_changes(&receipt.coordination_id)? {
            return Err(ClientError::NotAllowed(
                "the relay has no group change that follows the one this device joined at; ask \
                 the group's owner to update, then remove you and add you again",
            ));
        }
        applied
    }

    /// Applies the candidate after `place` in the group's order. If this device
    /// joined the group again and is before `place`, it takes nothing.
    pub(crate) fn apply_next_coordinator_candidate(
        &mut self,
        place: u64,
        receipt: &Receipt,
        candidate: Vec<u8>,
        request_id: &str,
    ) -> Result<NextCandidate, ClientError> {
        if let Some(at) = self.behind(receipt, place)? {
            return Ok(NextCandidate::OrderRestarted { at });
        }
        self.apply_coordinator_candidate(receipt, candidate, request_id)?;
        if self.behind(receipt, receipt.sequence)?.is_some() {
            return Err(ClientError::NotAllowed(
                "the relay left out a group change that this device has yet to read",
            ));
        }
        Ok(NextCandidate::Applied)
    }

    /// Where this device is in the receipt's order, if that is before `place`.
    fn behind(&self, receipt: &Receipt, place: u64) -> Result<Option<u64>, ClientError> {
        Ok(self
            .snapshot()?
            .groups
            .into_iter()
            .find(|group| group.coordination_id == receipt.coordination_id)
            .map(|group| group.coordinator_sequence)
            .filter(|at| *at < place))
    }

    /// Whether a group this device is in moved away from that mailbox.
    pub(crate) fn has_left_mailbox(&self, coordination_id: &[u8; 32]) -> Result<bool, ClientError> {
        let snapshot = self.snapshot()?;
        let mut former = snapshot
            .groups
            .iter()
            .flat_map(|group| &group.former_mailboxes);
        Ok(former.any(|former| former.coordination_id == coordination_id))
    }

    /// The relay gives this device nothing more of a mailbox the group left.
    pub(crate) fn close_former_mailbox(
        &mut self,
        group_id: [u8; 32],
        coordination_id: [u8; 32],
    ) -> Result<(), ClientError> {
        self.execute(ClientCommand::close_former_group_mailbox(
            command_id("close-mailbox", &hex::encode(coordination_id)),
            GroupId::from_bytes(group_id),
            coordination_id,
        )?)
    }

    fn misses_changes(&self, coordination_id: &[u8; 32]) -> Result<bool, ClientError> {
        Ok(self
            .snapshot()?
            .groups
            .iter()
            .any(|group| group.changes_missing && group.coordination_id == coordination_id))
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

    /// The relay stored a group relay item. A group application message
    /// becomes a `Sent` event naming its message id, and the core forgets it
    /// when the host acknowledges that event, as for a 1:1 message; the core
    /// forgets any other item now.
    pub(crate) fn group_item_delivered(&mut self, item_id: &str) -> Result<(), ClientError> {
        let message = self
            .snapshot()?
            .pending_outbound
            .into_iter()
            .find(|item| {
                item.item_id == item_id && item.kind == proto::OutboundKind::GroupMessage as i32
            })
            .and_then(|item| {
                proto::GroupApplicationCiphertext::decode(item.payload.as_slice()).ok()
            });
        match message {
            Some(ciphertext) => {
                self.mark_stored(item_id, hex::encode(ciphertext.message_id));
                Ok(())
            }
            None => self.forget_outbound(item_id),
        }
    }

    /// Signs the capability challenge of the connection for `coordination_id`
    /// inside the core.
    pub(crate) fn sign_group_relay_challenge(
        &self,
        group_id: [u8; 32],
        coordination_id: [u8; 32],
        nonce: [u8; 32],
    ) -> Result<Signature, ClientError> {
        Ok(self.core.sign_group_relay_challenge_at(
            GroupId::from_bytes(group_id),
            coordination_id,
            nonce,
        )?)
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
pub(super) fn command_id(prefix: &str, key: &str) -> String {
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

/// A group signal's request id: one digest of its group and ciphertext, so
/// it stays within the core's bound on request ids.
fn signal_request_id(coordination_id: &[u8; 32], ciphertext: &[u8]) -> String {
    let digest = Sha256::new()
        .chain_update(coordination_id)
        .chain_update(ciphertext)
        .finalize();
    format!("relay-group-signal-{}", hex::encode(digest))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_group_signals_request_id_fits_the_cores_bound_and_names_its_group_and_bytes() {
        let id = signal_request_id(&[7; 32], b"typing");
        assert!(
            id.len() <= pigeon_core::MAX_STABLE_ID_BYTES,
            "{} bytes",
            id.len()
        );
        assert_ne!(id, signal_request_id(&[8; 32], b"typing"));
        assert_ne!(id, signal_request_id(&[7; 32], b"stopped"));
    }
}

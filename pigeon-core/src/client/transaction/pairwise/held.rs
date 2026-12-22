// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Payloads from someone this user has not made a contact yet. They were
//! decrypted, so the relay's copy cannot stand in for them: a chat message
//! opens once. They wait in the checkpoint, in order, out of the host's sight,
//! and are deleted with the contact.

use prost::Message;
use sha2::{Digest, Sha256};

use super::pairwise_relationship;
use crate::client::ClientOutput;
use crate::client::transaction::PigeonClient;
use crate::storage::StateStore;
use crate::wire::proto;
use crate::{Error, SecureIdentity};

/// What one sender may have waiting. A message is at most about 130 KB, with
/// its attachment pointers.
const MAX_HELD_PER_CONTACT: usize = 64;
const MAX_HELD_BYTES_PER_CONTACT: usize = 512 * 1024;
/// What all senders together may have waiting, apart from the pending effect
/// budgets.
const MAX_HELD_BYTES: usize = 4 * 1024 * 1024;

/// Keeps `payload` until its sender is a contact. One that does not fit is
/// refused as [`Error::ClientFull`], which leaves the chat as it was, so the
/// relay keeps the message.
pub(in crate::client::transaction) fn hold_payload(
    candidate: &mut proto::ClientCheckpoint,
    contact: usize,
    payload: &proto::PairwisePayload,
) -> Result<(), Error> {
    let payload = payload.encode_to_vec();
    let held = &candidate.pairwise_contacts[contact].held_payloads;
    let total: usize = candidate.pairwise_contacts.iter().map(held_bytes).sum();
    if held.len() >= MAX_HELD_PER_CONTACT
        || held_bytes(&candidate.pairwise_contacts[contact]) + payload.len()
            > MAX_HELD_BYTES_PER_CONTACT
        || total + payload.len() > MAX_HELD_BYTES
    {
        return Err(Error::ClientFull(
            "messages from people who are not contacts yet",
        ));
    }
    candidate.pairwise_contacts[contact]
        .held_payloads
        .push(payload);
    Ok(())
}

fn held_bytes(contact: &proto::StoredPairwiseContact) -> usize {
    contact.held_payloads.iter().map(Vec::len).sum()
}

impl<S: StateStore, I: SecureIdentity> PigeonClient<S, I> {
    /// Applies, in order, what each contact sent before they were one. A
    /// payload that can never apply is dropped. One that cannot apply yet
    /// stays, with those behind it, for the next transaction.
    pub(in crate::client::transaction) fn stage_release_held(
        &self,
        command_id: &str,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
    ) -> Result<(), Error> {
        for contact in 0..candidate.pairwise_contacts.len() {
            let stored = &mut candidate.pairwise_contacts[contact];
            if stored.held_payloads.is_empty()
                || pairwise_relationship(stored)? != proto::PairwiseRelationship::Contact
            {
                continue;
            }
            let mut held = std::mem::take(&mut stored.held_payloads).into_iter();
            for (index, encoded) in held.by_ref().enumerate() {
                let payload = proto::PairwisePayload::decode(encoded.as_slice())
                    .map_err(|_| Error::Serialization)?;
                let before = (candidate.clone(), output.clone());
                let applied = self.stage_receive_payload(
                    &format!("{command_id}:held:{contact}:{index}"),
                    contact,
                    payload,
                    &Sha256::digest(&encoded),
                    candidate,
                    output,
                );
                if let Err(error) = applied {
                    (*candidate, *output) = before;
                    if error.may_clear() {
                        candidate.pairwise_contacts[contact]
                            .held_payloads
                            .push(encoded);
                        break;
                    }
                }
            }
            candidate.pairwise_contacts[contact]
                .held_payloads
                .extend(held);
        }
        Ok(())
    }
}

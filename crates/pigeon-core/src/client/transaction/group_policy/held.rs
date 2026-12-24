// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! A commit whose device list this client cannot check, because its host has
//! not pinned the directory key that signed it. Refusing it would cut the
//! client off from the group for good, and taking it on an admin's word would
//! let any admin add devices to anyone. So the group stands still until the key
//! is pinned: it takes no later commit and sends nothing.

use crate::Error;
use crate::client::transaction::PigeonClient;
use crate::client::{AppEvent, ClientOutput};
use crate::directory::{DeviceEvidence, DirectoryError};
use crate::group::{CoordinatorReceipt, GroupMutationCandidate, PigeonGroupPolicy};
use crate::identity::SecureIdentity;
use crate::storage::StateStore;
use crate::wire::{PROTOCOL_VERSION, proto};

/// What became of a coordinator entry that was not applied.
enum HeldEntry {
    /// It is not held: the caller settles the error.
    NotHeld,
    /// The group waits, and already did.
    Waits,
    /// The group waits from here on.
    NewlyHeld,
}

impl<S: StateStore, I: SecureIdentity> PigeonClient<S, I> {
    /// Settles a coordinator entry that failed with `error`: reads past it, or
    /// holds the group at it. Returns `false` if the group already waited, so
    /// nothing changed.
    pub(in crate::client::transaction) fn stage_rejected_commit(
        &self,
        command_id: &str,
        inbound: &proto::ApplyInbound,
        error: Error,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
    ) -> Result<bool, Error> {
        let may_consume = !is_unknown_signer(&error) || is_refused(candidate, inbound);
        if may_consume
            && self
                .stage_consume_rejected_group_coordinator(command_id, inbound, candidate, output)?
        {
            return Ok(true);
        }
        match self.stage_hold_group_commit(command_id, inbound, &error, candidate, output)? {
            HeldEntry::NotHeld => Err(error),
            HeldEntry::Waits => Ok(false),
            HeldEntry::NewlyHeld => {
                output.is_held = true;
                Ok(true)
            }
        }
    }

    /// Holds the group at the entry that failed with `error`, if only the
    /// directory key is missing. Entries behind a held one wait with it.
    fn stage_hold_group_commit(
        &self,
        command_id: &str,
        inbound: &proto::ApplyInbound,
        error: &Error,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
    ) -> Result<HeldEntry, Error> {
        let Ok((receipt, encoded)) = CoordinatorReceipt::decode_candidate(&inbound.payload) else {
            return Ok(HeldEntry::NotHeld);
        };
        let Some(stored) = candidate.groups.iter_mut().find(|stored| {
            PigeonGroupPolicy::decode(&stored.policy)
                .is_ok_and(|policy| policy.coordination_id() == receipt.coordination_id)
        }) else {
            return Ok(HeldEntry::NotHeld);
        };
        if !matches!(error, Error::Directory(DirectoryError::Untrusted)) {
            return Ok(match stored.held_commit {
                Some(_) => HeldEntry::Waits,
                None => HeldEntry::NotHeld,
            });
        }
        let policy = PigeonGroupPolicy::decode(&stored.policy)?;
        let Some(persons) = policy.persons() else {
            return Ok(HeldEntry::NotHeld);
        };
        let evidence =
            GroupMutationCandidate::decode(&encoded)?.evidence(persons, self.directory.as_ref())?;
        let lists = || evidence.devices.iter().filter_map(DeviceEvidence::as_list);
        let unknown = lists().find(|list| !list.is_trusted());
        let Some(list) = unknown.or(lists().next()) else {
            return Ok(HeldEntry::NotHeld);
        };
        let held = proto::HeldGroupCommit {
            account: Some(list.held().list().account().to_proto()),
            signer_id: list.signer().to_vec(),
            is_refused: false,
        };
        if stored.held_commit.as_ref() == Some(&held) {
            return Ok(HeldEntry::Waits);
        }
        stored.held_commit = Some(held.clone());
        output.events.push(AppEvent {
            inner: proto::AppEvent {
                version: PROTOCOL_VERSION,
                event_id: format!("{command_id}:held"),
                body: Some(proto::app_event::Body::GroupCommitHeld(
                    proto::GroupCommitHeld {
                        group_id: stored.group_id.clone(),
                        held: Some(held),
                    },
                )),
            },
        });
        Ok(HeldEntry::NewlyHeld)
    }

    /// Marks the held commit as one to refuse when the host gives its entry
    /// again. The entry itself is not kept.
    pub(in crate::client::transaction) fn stage_refuse_group_commit(
        &self,
        refusal: &proto::RefuseGroupCommit,
        candidate: &mut proto::ClientCheckpoint,
    ) -> Result<bool, Error> {
        let held = candidate
            .groups
            .iter_mut()
            .find(|stored| stored.group_id == refusal.group_id)
            .ok_or(Error::InvalidKey)?
            .held_commit
            .as_mut()
            .filter(|held| held.signer_id == refusal.signer_id && !held.is_refused);
        Ok(held.is_some_and(|held| {
            held.is_refused = true;
            true
        }))
    }
}

/// Whether the host refused the commit the entry's group waits at. Entries
/// behind that one do not follow the receipts read so far, so they never get here.
fn is_refused(candidate: &proto::ClientCheckpoint, inbound: &proto::ApplyInbound) -> bool {
    CoordinatorReceipt::decode_candidate(&inbound.payload).is_ok_and(|(receipt, _)| {
        candidate.groups.iter().any(|stored| {
            stored
                .held_commit
                .as_ref()
                .is_some_and(|held| held.is_refused)
                && PigeonGroupPolicy::decode(&stored.policy)
                    .is_ok_and(|policy| policy.coordination_id() == receipt.coordination_id)
        })
    })
}

/// Whether only the directory key that signed a commit's device list is
/// missing.
fn is_unknown_signer(error: &Error) -> bool {
    matches!(error, Error::Directory(DirectoryError::Untrusted))
}

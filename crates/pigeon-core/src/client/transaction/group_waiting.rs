// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Welcomes back into a group that this client cannot accept yet. The relay gives
//! a Welcome out only a few times, so this client keeps it until it has the device
//! lists, or has read as much of the group's order, that let it in.

use sha2::{Digest, Sha256};

use super::group_join::Joined;
use super::group_messaging::security_warning;
use super::{GROUP_SECURITY_MISSING_CHANGES_CODE, PigeonClient};
use crate::Error;
use crate::client::ClientOutput;
use crate::group::GroupId;
use crate::identity::SecureIdentity;
use crate::storage::StateStore;
use crate::wire::{MAX_MLS_OBJECT_BYTES, MEMBER_ID_BYTES, proto};

const MAX_WAITING: usize = 16;
const MAX_WAITING_BYTES: usize = 4 * MAX_MLS_OBJECT_BYTES;
/// What one contact may take of that, so they cannot push out the others'.
const MAX_WAITING_BYTES_PER_CONTACT: usize = 2 * MAX_MLS_OBJECT_BYTES;

impl<S: StateStore, I: SecureIdentity> PigeonClient<S, I> {
    /// Tries each Welcome again that was not tried with what this client knows.
    pub(super) fn stage_join_waiting(
        &self,
        command_id: &str,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
    ) -> Result<(), Error> {
        for (index, waiting) in candidate
            .waiting_group_welcomes
            .clone()
            .into_iter()
            .enumerate()
        {
            let known = known_about(candidate, &waiting.group_id);
            if waiting.tried_with == known {
                continue;
            }
            let id = format!("{command_id}:waiting:{index}");
            let before = (candidate.clone(), output.clone());
            let is_over = match self.stage_join_group(&id, &waiting, candidate, output) {
                Ok(Joined::Settled) => true,
                Ok(Joined::Waits(_)) => false,
                Err(error) => {
                    (*candidate, *output) = before;
                    if error.may_clear() {
                        continue;
                    }
                    true
                }
            };
            let kept = &mut candidate.waiting_group_welcomes;
            if is_over {
                kept.retain(|kept| *kept != waiting);
            } else if let Some(kept) = kept.iter_mut().find(|kept| **kept == waiting) {
                kept.tried_with = known;
            }
        }
        Ok(())
    }
}

pub(super) fn keep_waiting(
    command_id: &str,
    mut waiting: proto::WaitingGroupWelcome,
    group_id: GroupId,
    candidate: &mut proto::ClientCheckpoint,
    output: &mut ClientOutput,
) {
    waiting.group_id = group_id.as_bytes().to_vec();
    waiting.tried_with = known_about(candidate, &waiting.group_id);
    let contact = waiting.notified_by.clone();
    let kept = &mut candidate.waiting_group_welcomes;
    kept.retain(|kept| kept.group_id != waiting.group_id || kept.notified_by != contact);
    kept.push(waiting);
    let mut dropped = Vec::new();
    while let Some(index) = one_too_many(kept, &contact) {
        dropped.push(kept.remove(index));
    }
    for (index, welcome) in dropped.iter().enumerate() {
        let stored = candidate
            .groups
            .iter()
            .find(|stored| stored.group_id == welcome.group_id);
        if let Some(stored) = stored {
            output.events.push(security_warning(
                format!("{command_id}:welcome-dropped:{index}"),
                stored,
                GROUP_SECURITY_MISSING_CHANGES_CODE,
                &Sha256::digest(&welcome.welcome),
            ));
        }
    }
}

/// The oldest Welcome of `contact`, when theirs are too many, or else the oldest
/// of all, when those are.
fn one_too_many(kept: &[proto::WaitingGroupWelcome], contact: &[u8]) -> Option<usize> {
    let bytes = |of: &dyn Fn(&proto::WaitingGroupWelcome) -> bool| {
        let sizes = kept.iter().filter(|kept| of(kept));
        sizes.map(|kept| kept.welcome.len()).sum::<usize>()
    };
    let is_theirs = |kept: &proto::WaitingGroupWelcome| kept.notified_by == contact;
    if bytes(&is_theirs) > MAX_WAITING_BYTES_PER_CONTACT {
        return kept.iter().position(is_theirs);
    }
    (kept.len() > MAX_WAITING || bytes(&|_| true) > MAX_WAITING_BYTES).then_some(0)
}

/// What decides whether a Welcome into the group is let in, as a digest.
fn known_about(state: &proto::ClientCheckpoint, group_id: &[u8]) -> Vec<u8> {
    let mut known = Sha256::new();
    for person in &state.persons {
        known.update(&person.person_id);
        known.update(Sha256::digest(&person.signed_list));
        known.update(Sha256::digest(&person.linked_devices));
    }
    for group in state
        .groups
        .iter()
        .filter(|group| group.group_id == group_id)
    {
        known.update(group.epoch.to_be_bytes());
    }
    known.finalize().to_vec()
}

pub(super) fn is_valid_waiting(waiting: &proto::WaitingGroupWelcome) -> bool {
    waiting.group_id.len() == 32
        && waiting.welcome.len() <= MAX_MLS_OBJECT_BYTES
        && matches!(waiting.notified_by.len(), 0 | MEMBER_ID_BYTES)
        && waiting.tried_with.len() == 32
}

#[cfg(test)]
mod tests {
    use super::*;

    fn waiting(contact: u8, bytes: usize) -> proto::WaitingGroupWelcome {
        proto::WaitingGroupWelcome {
            group_id: vec![bytes as u8; 32],
            welcome: vec![0; bytes],
            notified_by: vec![contact; MEMBER_ID_BYTES],
            tried_with: vec![0; 32],
        }
    }

    #[test]
    fn a_contact_pushes_out_only_their_own_welcomes() {
        let large = MAX_MLS_OBJECT_BYTES;
        let kept = [waiting(1, 1_000), waiting(2, large), waiting(2, large)];
        assert_eq!(one_too_many(&kept, &[2; MEMBER_ID_BYTES]), None);
        let kept = [&kept[..], &[waiting(2, 1)]].concat();
        assert_eq!(one_too_many(&kept, &[2; MEMBER_ID_BYTES]), Some(1));
    }
}

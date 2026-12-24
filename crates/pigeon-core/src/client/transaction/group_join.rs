// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Joining a group from its Welcome, for the first time or again.

use super::PigeonClient;
use super::checkpoint::{open_mls, save_mls, stored_group_at};
use super::group_creation::group_created_event;
use super::group_readmission::Readmission;
use super::group_waiting::keep_waiting;
use super::group_welcome::take_fetched_welcome;
use super::pairwise::is_blocked;
use crate::Error;
use crate::client::ClientOutput;
use crate::group::{GroupEngine, GroupId, JoinedGroup, RecoveryProposal};
use crate::identity::{GroupInviteReplyInbox, GroupInviteTicket, SecureIdentity};
use crate::storage::{MlsScope, StateStore};
use crate::wire::proto;

impl<S: StateStore, I: SecureIdentity> PigeonClient<S, I> {
    /// Joins from a fetched Welcome drop, only if a pending fetch's notice
    /// names its hash. A Welcome whose adder this client blocked is consumed
    /// without a join or an event, and ends the invite join it answers
    /// (ADR 0015).
    pub(super) fn stage_apply_group_welcome(
        &self,
        command_id: &str,
        inbound: &proto::ApplyInbound,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
    ) -> Result<(), Error> {
        let notified_by = take_fetched_welcome(candidate, &inbound.payload)?;
        let waiting = proto::WaitingGroupWelcome {
            group_id: Vec::new(),
            welcome: inbound.payload.clone(),
            notified_by,
            tried_with: Vec::new(),
        };
        match self.stage_join_group(command_id, &waiting, candidate, output)? {
            Joined::Settled => Ok(()),
            Joined::Waits(engine) => {
                self.stage_want_group_lists(command_id, engine.policy(), candidate, output)?;
                keep_waiting(command_id, waiting, engine.group_id(), candidate, output);
                Ok(())
            }
        }
    }

    pub(super) fn stage_join_group(
        &self,
        command_id: &str,
        arrived: &proto::WaitingGroupWelcome,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
    ) -> Result<Joined, Error> {
        let mut mls_storage = open_mls(candidate, MlsScope::everything())?;
        let JoinedGroup {
            engine,
            adder,
            place,
        } = GroupEngine::join_welcome_from(&self.identity, &mut mls_storage, &arrived.welcome)?;
        let known = candidate
            .groups
            .iter()
            .position(|group| group.group_id.as_slice() == engine.group_id().as_bytes());
        if let Some(index) = known {
            let known = &candidate.groups[index];
            match self.readmits(candidate, known, &engine, adder, &arrived.notified_by)? {
                Readmission::Waits if !is_blocked(candidate, adder) => {
                    return Ok(Joined::Waits(Box::new(engine)));
                }
                Readmission::Allowed | Readmission::Waits => {}
                Readmission::Refused => return Err(Error::InvalidSignature),
            }
        }
        if is_blocked(candidate, adder) {
            settle_invite_join(candidate, engine.group_id(), false)?;
            return Ok(Joined::Settled);
        }
        let upgraded_from = self.replaced_group(candidate, &engine, adder)?;
        let mut upgrade = None;
        if let Some(index) = known {
            upgrade = candidate
                .groups
                .remove(index)
                .upgrade
                .filter(|known| known.is_done);
            forget_group_work(candidate, engine.group_id());
        }
        save_mls(candidate, &mls_storage)?;
        candidate.groups.push(proto::StoredGroup {
            upgraded_from,
            upgrade,
            ..stored_group_at(&engine, place)
        });
        settle_invite_join(candidate, engine.group_id(), true)?;
        output
            .events
            .push(group_created_event(format!("{command_id}:joined"), &engine));
        self.plan_first_introduction(engine.policy(), candidate)?;
        self.stage_want_group_lists(command_id, engine.policy(), candidate, output)?;
        Ok(Joined::Settled)
    }
}

pub(super) enum Joined {
    Settled,
    Waits(Box<GroupEngine>),
}

/// Drops what was in flight for a group's earlier membership. Its MLS state is
/// already replaced.
fn forget_group_work(candidate: &mut proto::ClientCheckpoint, group_id: GroupId) {
    let id = group_id.as_bytes().as_slice();
    candidate
        .pending_group_mutations
        .retain(|item| item.group_id != id);
    candidate
        .pending_group_additions
        .retain(|item| item.group_id != id);
    candidate
        .pending_group_invitations
        .retain(|item| item.group_id != id);
    candidate
        .pending_group_leaves
        .retain(|item| item.group_id != id);
    candidate
        .pending_group_welcomes
        .retain(|item| item.group_id != id);
    candidate
        .pending_group_acknowledgements
        .retain(|item| item.group_id != id);
    candidate
        .buffered_group_messages
        .retain(|item| item.group_id != id);
    candidate
        .pending_group_devices
        .retain(|item| item.group_id != id);
    let mut recoveries = std::mem::take(&mut candidate.pending_group_recoveries);
    recoveries.retain(|pending| {
        !RecoveryProposal::decode(&pending.proposal)
            .is_ok_and(|proposal| proposal.group_id().as_slice() == id)
    });
    candidate.pending_group_recoveries = recoveries;
    release_deferred_events(candidate, id);
    candidate
        .waiting_group_welcomes
        .retain(|item| item.group_id != id);
}

/// Shows the host what waited for the relay to take this member's capability in
/// a mailbox that no longer matters.
pub(super) fn release_deferred_events(candidate: &mut proto::ClientCheckpoint, group_id: &[u8]) {
    let (deferred, kept) = std::mem::take(&mut candidate.deferred_events)
        .into_iter()
        .partition::<Vec<_>, _>(|deferred| deferred.group_id == group_id);
    candidate.deferred_events = kept;
    candidate
        .pending_events
        .extend(deferred.into_iter().filter_map(|deferred| deferred.event));
}

/// Ends the approved invite join for `group_id`, if there is one: joined, or
/// rejected when this client refused the Welcome.
fn settle_invite_join(
    candidate: &mut proto::ClientCheckpoint,
    group_id: GroupId,
    joined: bool,
) -> Result<(), Error> {
    for join in &mut candidate.group_invite_joins {
        let Ok(ticket) = GroupInviteTicket::decode(&join.ticket) else {
            continue;
        };
        if join.progress != proto::GroupInviteProgress::Approved as i32
            || ticket.group_id() != group_id
        {
            continue;
        }
        if joined && join.reply_address.is_empty() {
            join.reply_address =
                GroupInviteReplyInbox::import_state(&join.reply_inbox_state, &ticket)?
                    .address()
                    .to_vec();
        }
        join.reply_inbox_state.clear();
        join.progress = if joined {
            proto::GroupInviteProgress::Joined
        } else {
            proto::GroupInviteProgress::Rejected
        } as i32;
    }
    Ok(())
}

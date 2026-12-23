// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Joining a group from its Welcome, for the first time or again.

use super::PigeonClient;
use super::checkpoint::{open_mls, save_mls, stored_group_at};
use super::group_creation::group_created_event;
use super::group_welcome::take_fetched_welcome;
use super::pairwise::is_blocked;
use crate::Error;
use crate::client::ClientOutput;
use crate::group::{GroupEngine, GroupId, JoinedGroup, PigeonGroupPolicy, RecoveryProposal};
use crate::identity::{
    GroupInviteReplyInbox, GroupInviteTicket, MemberId, SecureIdentity, SigningPublicKey,
};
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
        let mut mls_storage = open_mls(candidate, MlsScope::everything())?;
        let JoinedGroup {
            engine,
            adder,
            place,
        } = GroupEngine::join_welcome_from(&self.identity, &mut mls_storage, &inbound.payload)?;
        let known = candidate
            .groups
            .iter()
            .position(|group| group.group_id.as_slice() == engine.group_id().as_bytes());
        if let Some(index) = known
            && !self.readmits(
                candidate,
                &candidate.groups[index],
                &engine,
                adder,
                &notified_by,
            )?
        {
            return Err(Error::InvalidSignature);
        }
        if is_blocked(candidate, adder) {
            return settle_invite_join(candidate, engine.group_id(), false);
        }
        if let Some(index) = known {
            candidate.groups.remove(index);
            forget_group_work(candidate, engine.group_id());
        }
        save_mls(candidate, &mls_storage)?;
        candidate.groups.push(stored_group_at(&engine, place));
        settle_invite_join(candidate, engine.group_id(), true)?;
        output
            .events
            .push(group_created_event(format!("{command_id}:joined"), &engine));
        self.stage_want_group_lists(command_id, engine.policy(), candidate, output)
    }

    /// Whether a Welcome into a group this client knows adds it back, rather
    /// than replaying an old one or passing a fork off as the group.
    ///
    /// The group must have the same owner and be past the last epoch this
    /// client saw, so nothing issued before a removal reopens the group. The
    /// adder must have been an admin then, or this user must have asked to join
    /// by link: a Welcome does not prove that later admins were promoted. This
    /// client may still think it is a member, when it was removed while
    /// offline.
    fn readmits(
        &self,
        candidate: &proto::ClientCheckpoint,
        known: &proto::StoredGroup,
        rejoined: &GroupEngine,
        adder: MemberId,
        notified_by: &[u8],
    ) -> Result<bool, Error> {
        let last_seen = PigeonGroupPolicy::decode(&known.policy)?;
        let policy = rejoined.policy();
        let asked = candidate.group_invite_joins.iter().any(|join| {
            join.progress == proto::GroupInviteProgress::Approved as i32
                && GroupInviteTicket::decode(&join.ticket)
                    .is_ok_and(|ticket| ticket.group_id() == rejoined.group_id())
        });
        let is_admin = |admin: &SigningPublicKey| MemberId::of(admin) == adder;
        Ok(!last_seen.dissolved()
            && policy.founder() == last_seen.founder()
            && rejoined.epoch() > known.epoch
            && last_seen.has_same_owner(policy)
            && (asked
                || last_seen.admins().iter().any(is_admin)
                || self.readmits_device(candidate, &last_seen, policy, adder, notified_by)?))
    }

    /// The same for a device listed again, whose person may have changed every
    /// device it knew. An adder this client holds in the device list of a
    /// person who was an admin counts as that admin. So does whoever another of
    /// the user's own devices in the group sent the notice for.
    fn readmits_device(
        &self,
        candidate: &proto::ClientCheckpoint,
        last_seen: &PigeonGroupPolicy,
        policy: &PigeonGroupPolicy,
        adder: MemberId,
        notified_by: &[u8],
    ) -> Result<bool, Error> {
        let (Some(before), Some(after)) = (last_seen.persons(), policy.persons()) else {
            return Ok(false);
        };
        let local = self.member_id()?;
        let is_own_device = self.own_devices(candidate)?.iter().any(|device| {
            device.as_bytes().as_slice() == notified_by
                && after.person_of(device).is_some()
                && after.person_of(device) == after.person_of(&local)
        });
        if is_own_device {
            return Ok(true);
        }
        for (id, _) in before.iter().filter(|(id, _)| before.is_admin(id)) {
            let known = self.person_in(candidate, id)?;
            if known.is_some_and(|person| person.effective_devices().contains(&adder)) {
                return Ok(true);
            }
        }
        Ok(false)
    }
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
    let (deferred, kept) = std::mem::take(&mut candidate.deferred_events)
        .into_iter()
        .partition::<Vec<_>, _>(|deferred| deferred.group_id == id);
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

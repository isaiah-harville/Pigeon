// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! How a version 4 policy changes: every member is one device.

use super::person_transitions::{Changed, PersonChange};
use super::transitions::settings_transition;
use super::{MIN_GROUP_MEMBERS, PigeonGroupPolicy, PolicyError};
use crate::group::{GroupAction, PolicyEventKind};
use crate::identity::{GroupMemberKeys, SigningPublicKey};

pub(super) fn device_transition(
    prior: &PigeonGroupPolicy,
    next: &mut PigeonGroupPolicy,
    action: &GroupAction,
) -> Result<Changed, PolicyError> {
    let (kind, actor, subjects) = match action {
        GroupAction::Add { actor, member_keys } => {
            prior.require_admin(actor)?;
            if member_keys.is_empty() {
                return Err(PolicyError::InvalidRoster);
            }
            for keys in member_keys {
                if prior.has_member(&keys.member_identity()) {
                    return Err(PolicyError::InvalidRoster);
                }
                keys.verify(prior.founder, prior.group_id)
                    .map_err(|_| PolicyError::InvalidRoster)?;
            }
            next.member_keys.extend(member_keys.iter().cloned());
            next.member_keys
                .sort_unstable_by_key(GroupMemberKeys::member_identity);
            next.members = next
                .member_keys
                .iter()
                .map(GroupMemberKeys::member_identity)
                .collect();
            let mut subjects: Vec<_> = member_keys
                .iter()
                .map(GroupMemberKeys::member_identity)
                .collect();
            subjects.sort_unstable();
            (PolicyEventKind::MemberAdded, *actor, subjects)
        }
        GroupAction::Remove { actor, subject } => {
            prior.require_admin(actor)?;
            if actor == subject || *subject == prior.founder || !prior.has_member(subject) {
                return Err(PolicyError::Unauthorized);
            }
            require_can_shrink(next)?;
            remove_identity(&mut next.members, subject);
            remove_identity(&mut next.admins, subject);
            remove_member_keys(&mut next.member_keys, subject);
            (PolicyEventKind::MemberRemoved, *actor, vec![*subject])
        }
        GroupAction::Leave { actor, committer } => {
            if *actor == prior.founder
                || actor == committer
                || !prior.has_member(actor)
                || !prior.has_admin(committer)
            {
                return Err(PolicyError::Unauthorized);
            }
            require_can_shrink(next)?;
            remove_identity(&mut next.members, actor);
            remove_identity(&mut next.admins, actor);
            remove_member_keys(&mut next.member_keys, actor);
            (PolicyEventKind::MemberLeft, *actor, vec![*actor])
        }
        GroupAction::Promote { actor, subject } => {
            prior.require_admin(actor)?;
            if !prior.has_member(subject) || prior.has_admin(subject) {
                return Err(PolicyError::InvalidRoster);
            }
            next.admins.push(*subject);
            next.admins.sort_unstable();
            (PolicyEventKind::AdminPromoted, *actor, vec![*subject])
        }
        GroupAction::Demote { actor, subject } => {
            prior.require_admin(actor)?;
            if actor == subject || *subject == prior.founder || !prior.has_admin(subject) {
                return Err(PolicyError::Unauthorized);
            }
            remove_identity(&mut next.admins, subject);
            (PolicyEventKind::AdminDemoted, *actor, vec![*subject])
        }
        action => return settings_transition(prior, next, action),
    };
    let change = PersonChange {
        subjects,
        ..PersonChange::default()
    };
    Ok((kind, actor, change))
}

fn require_can_shrink(policy: &PigeonGroupPolicy) -> Result<(), PolicyError> {
    (policy.members.len() > MIN_GROUP_MEMBERS)
        .then_some(())
        .ok_or(PolicyError::InvalidRoster)
}

fn remove_identity(identities: &mut Vec<SigningPublicKey>, identity: &SigningPublicKey) {
    if let Ok(index) = identities.binary_search(identity) {
        identities.remove(index);
    }
}

fn remove_member_keys(keys: &mut Vec<GroupMemberKeys>, identity: &SigningPublicKey) {
    if let Ok(index) = keys.binary_search_by_key(identity, GroupMemberKeys::member_identity) {
        keys.remove(index);
    }
}

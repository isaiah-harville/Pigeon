// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! How a version 5 or 6 policy changes: roles and membership go by person.

use std::collections::BTreeSet;

use super::persons::GroupPersons;
use super::state::admin_devices;
use super::transitions::{difference, settings_transition};
use super::{PigeonGroupPolicy, PolicyError};
use crate::directory::{DeviceEvidence, PersonId};
use crate::group::{GroupAction, PolicyEvent, PolicyEventKind};
use crate::identity::{GroupMemberKeys, MemberId, SigningPublicKey};

/// What a change did, before the revision is raised.
#[derive(Default)]
pub(super) struct PersonChange {
    pub(super) subjects: Vec<SigningPublicKey>,
    pub(super) removed: Vec<SigningPublicKey>,
    pub(super) person: Option<PersonId>,
}

impl PigeonGroupPolicy {
    pub(super) fn persons_mut(&mut self) -> Result<&mut GroupPersons, PolicyError> {
        self.persons
            .as_mut()
            .ok_or(PolicyError::UnexpectedTransition)
    }

    fn require_person(&self, identity: &SigningPublicKey) -> Result<PersonId, PolicyError> {
        self.person_of(*identity).ok_or(PolicyError::Unauthorized)
    }

    pub(super) fn add_persons(
        &mut self,
        member_keys: &[GroupMemberKeys],
        evidence: &[DeviceEvidence],
    ) -> Result<PersonChange, PolicyError> {
        let added = device_ids(member_keys);
        self.persons_mut()?.add(&added, evidence)?;
        let subjects = self.add_leaves(member_keys)?;
        Ok(PersonChange {
            subjects,
            ..PersonChange::default()
        })
    }

    pub(super) fn remove_person(
        &mut self,
        actor: &SigningPublicKey,
        person: PersonId,
    ) -> Result<PersonChange, PolicyError> {
        if self.require_person(actor)? == person {
            return Err(PolicyError::Unauthorized);
        }
        let devices = self.persons_mut()?.remove(&person)?;
        Ok(PersonChange {
            subjects: self.remove_leaves(&devices),
            person: Some(person),
            ..PersonChange::default()
        })
    }

    pub(super) fn sync_devices(
        &mut self,
        evidence: &DeviceEvidence,
        member_keys: &[GroupMemberKeys],
    ) -> Result<PersonChange, PolicyError> {
        let added = device_ids(member_keys);
        let followed = self.persons_mut()?.follow(evidence, &added)?;
        let removed = self.remove_leaves(&followed.removed);
        let subjects = self.add_leaves(member_keys)?;
        Ok(PersonChange {
            subjects,
            removed,
            person: Some(evidence.person_id()),
        })
    }

    pub(super) fn reject_device(
        &mut self,
        actor: &SigningPublicKey,
        device: &SigningPublicKey,
    ) -> Result<PersonChange, PolicyError> {
        let person = self.require_person(actor)?;
        let id = MemberId::of(device);
        self.persons_mut()?.reject(id, MemberId::of(actor))?;
        Ok(PersonChange {
            subjects: self.remove_leaves(&BTreeSet::from([id])),
            person: Some(person),
            ..PersonChange::default()
        })
    }

    /// Gives `subject`'s person the admin role, or takes it.
    pub(super) fn set_person_admin(
        &mut self,
        actor: &SigningPublicKey,
        subject: &SigningPublicKey,
        is_admin: bool,
    ) -> Result<PersonChange, PolicyError> {
        let person = self.person_of(*subject).ok_or(PolicyError::InvalidRoster)?;
        let is_own = self.require_person(actor)? == person;
        let persons = self.persons_mut()?;
        if !is_admin && (is_own || person == persons.owner()) {
            return Err(PolicyError::Unauthorized);
        }
        let changed = if is_admin {
            persons.admins.insert(person)
        } else {
            persons.admins.remove(&person)
        };
        if !changed {
            return Err(PolicyError::InvalidRoster);
        }
        self.refresh_admins();
        let theirs = |member: &&SigningPublicKey| self.person_of(**member) == Some(person);
        let first = self.members.iter().find(theirs).copied();
        Ok(PersonChange {
            subjects: first.into_iter().collect(),
            person: Some(person),
            ..PersonChange::default()
        })
    }

    fn add_leaves(
        &mut self,
        member_keys: &[GroupMemberKeys],
    ) -> Result<Vec<SigningPublicKey>, PolicyError> {
        for keys in member_keys {
            keys.verify(self.founder, self.group_id)
                .map_err(|_| PolicyError::InvalidRoster)?;
        }
        self.member_keys.extend(member_keys.iter().cloned());
        self.refresh_members();
        let mut added: Vec<_> = member_keys
            .iter()
            .map(GroupMemberKeys::member_identity)
            .collect();
        added.sort_unstable();
        Ok(added)
    }

    fn remove_leaves(&mut self, devices: &BTreeSet<MemberId>) -> Vec<SigningPublicKey> {
        let (removed, kept) = std::mem::take(&mut self.member_keys)
            .into_iter()
            .partition::<Vec<_>, _>(|keys| {
                devices.contains(&MemberId::of(&keys.member_identity()))
            });
        self.member_keys = kept;
        self.refresh_members();
        removed
            .iter()
            .map(GroupMemberKeys::member_identity)
            .collect()
    }

    fn refresh_members(&mut self) {
        self.member_keys
            .sort_unstable_by_key(GroupMemberKeys::member_identity);
        self.members = self
            .member_keys
            .iter()
            .map(GroupMemberKeys::member_identity)
            .collect();
        self.refresh_admins();
    }

    fn refresh_admins(&mut self) {
        if let Some(persons) = &self.persons {
            self.admins = admin_devices(persons, &self.members);
        }
    }

    /// The action that would turn this version 5 or 6 policy into `next`. The caller
    /// applies it and compares, so a wrong guess is refused.
    pub(super) fn action_between(
        &self,
        next: &Self,
        actor: SigningPublicKey,
        evidence: &[DeviceEvidence],
    ) -> Result<GroupAction, PolicyError> {
        let (Some(before), Some(after)) = (&self.persons, &next.persons) else {
            return Err(PolicyError::UnexpectedTransition);
        };
        if self.coordination_id != next.coordination_id {
            return Ok(GroupAction::DropLostAdmins {
                actor,
                evidence: evidence.to_vec(),
                coordination_id: next.coordination_id,
            });
        }
        let member_keys = || {
            next.member_keys
                .iter()
                .filter(|keys| !self.members.contains(&keys.member_identity()))
                .cloned()
                .collect()
        };
        let adds_persons = after.iter().any(|(id, _)| before.get(id).is_none());
        let gone = before.iter().find(|(id, _)| after.get(id).is_none());
        let promoted = next.role_change(self);
        let demoted = self.role_change(next);
        Ok(
            if let [evidence] = evidence
                && before.has_person_in(evidence)
            {
                GroupAction::SyncDevices {
                    actor,
                    evidence: evidence.clone(),
                    member_keys: member_keys(),
                }
            } else if adds_persons {
                GroupAction::AddPersons {
                    actor,
                    member_keys: member_keys(),
                    evidence: evidence.to_vec(),
                }
            } else if !evidence.is_empty() {
                return Err(PolicyError::UnexpectedTransition);
            } else if let Some((person, _)) = gone {
                GroupAction::RemovePerson {
                    actor,
                    person: *person,
                }
            } else if let Some(subject) = promoted {
                GroupAction::Promote { actor, subject }
            } else if let Some(subject) = demoted {
                GroupAction::Demote { actor, subject }
            } else if self.name != next.name {
                GroupAction::Rename {
                    actor,
                    name: next.name.clone(),
                }
            } else if self.relay_url != next.relay_url {
                GroupAction::SetRelay {
                    actor,
                    relay_url: next.relay_url.clone(),
                }
            } else if !self.dissolved && next.dissolved {
                GroupAction::Dissolve { actor }
            } else {
                return Err(PolicyError::UnexpectedTransition);
            },
        )
    }

    /// A device of someone who is an admin here and not in `other`.
    fn role_change(&self, other: &Self) -> Option<SigningPublicKey> {
        difference(&self.admins, &other.admins).first().copied()
    }
}

pub(super) type Changed = (PolicyEventKind, SigningPublicKey, PersonChange);

pub(super) fn person_transition(
    prior: &PigeonGroupPolicy,
    next: &mut PigeonGroupPolicy,
    action: &GroupAction,
) -> Result<Changed, PolicyError> {
    Ok(match action {
        GroupAction::AddPersons {
            actor,
            member_keys,
            evidence,
        } => {
            prior.require_admin(actor)?;
            if member_keys.is_empty() {
                return Err(PolicyError::InvalidRoster);
            }
            let change = next.add_persons(member_keys, evidence)?;
            (PolicyEventKind::MemberAdded, *actor, change)
        }
        GroupAction::Remove { actor, subject } => {
            let person = prior.person_of(*subject).ok_or(PolicyError::Unauthorized)?;
            let action = GroupAction::RemovePerson {
                actor: *actor,
                person,
            };
            person_transition(prior, next, &action)?
        }
        GroupAction::RemovePerson { actor, person } => {
            prior.require_admin(actor)?;
            let change = next.remove_person(actor, *person)?;
            (PolicyEventKind::MemberRemoved, *actor, change)
        }
        GroupAction::SyncDevices {
            actor,
            evidence,
            member_keys,
        } => {
            prior.require_commits_requests(actor)?;
            let change = next.sync_devices(evidence, member_keys)?;
            if !next.has_member(actor) {
                return Err(PolicyError::Unauthorized);
            }
            (PolicyEventKind::DevicesChanged, *actor, change)
        }
        GroupAction::DropLostAdmins {
            actor,
            evidence,
            coordination_id,
        } => {
            let change = next.drop_lost_admins(actor, evidence, *coordination_id)?;
            (PolicyEventKind::DevicesChanged, *actor, change)
        }
        GroupAction::RejectDevice {
            actor,
            committer,
            device,
        } => {
            prior.require_commits_requests(committer)?;
            if **device == *committer {
                return Err(PolicyError::Unauthorized);
            }
            let change = next.reject_device(actor, device)?;
            (PolicyEventKind::DeviceRejected, *actor, change)
        }
        GroupAction::Leave { actor, committer } => {
            prior.require_commits_requests(committer)?;
            let person = prior.person_of(*actor).ok_or(PolicyError::Unauthorized)?;
            let change = next.remove_person(committer, person)?;
            (PolicyEventKind::MemberLeft, *actor, change)
        }
        GroupAction::Promote { actor, subject } => {
            prior.require_admin(actor)?;
            let change = next.set_person_admin(actor, subject, true)?;
            (PolicyEventKind::AdminPromoted, *actor, change)
        }
        GroupAction::Demote { actor, subject } => {
            prior.require_admin(actor)?;
            let change = next.set_person_admin(actor, subject, false)?;
            (PolicyEventKind::AdminDemoted, *actor, change)
        }
        GroupAction::Add { .. } | GroupAction::SetMesh { .. } => {
            return Err(PolicyError::UnexpectedTransition);
        }
        action => settings_transition(prior, next, action)?,
    })
}

fn device_ids(member_keys: &[GroupMemberKeys]) -> BTreeSet<MemberId> {
    member_keys
        .iter()
        .map(|keys| MemberId::of(&keys.member_identity()))
        .collect()
}

/// The action an event of a version 5 or 6 group stands for, by the member who sent
/// its proposal rather than the one who committed it.
pub(super) fn proposed_action(
    next: &PigeonGroupPolicy,
    event: &PolicyEvent,
) -> Result<Option<GroupAction>, PolicyError> {
    let actor = event.actor;
    let committer = || {
        let is_other = |member: &&SigningPublicKey| **member != actor;
        let committers = if next.lacks_admins() {
            &next.members
        } else {
            &next.admins
        };
        committers
            .iter()
            .find(is_other)
            .copied()
            .ok_or(PolicyError::UnexpectedTransition)
    };
    Ok(match (event.kind, event.subjects.as_slice()) {
        (PolicyEventKind::MemberLeft, _) => Some(GroupAction::Leave {
            actor,
            committer: committer()?,
        }),
        (PolicyEventKind::DeviceRejected, [device]) => Some(GroupAction::RejectDevice {
            actor,
            committer: if next.commits_requests(actor) {
                actor
            } else {
                committer()?
            },
            device: Box::new(*device),
        }),
        _ => None,
    })
}

use unicode_general_category::{GeneralCategory, get_general_category};
use unicode_normalization::UnicodeNormalization;

use super::{MIN_GROUP_MEMBERS, POLICY_VERSION, PROTOCOL_VERSION, PigeonGroupPolicy, PolicyError};
use crate::group::{GroupAction, PolicyEvent, PolicyEventKind};
use crate::identity::{GroupMemberKeys, SigningPublicKey};
use crate::wire::{MAX_GROUP_MEMBERS, MAX_GROUP_NAME_BYTES, MAX_GROUP_NAME_SCALARS, proto};

impl PigeonGroupPolicy {
    /// Checks that `event` is the event of the transition from `self` to
    /// `next`.
    pub(crate) fn validate_event(
        &self,
        next: &Self,
        event: &PolicyEvent,
    ) -> Result<(), PolicyError> {
        if self.group_id != next.group_id
            || self.coordination_id != next.coordination_id
            || event.revision != next.revision
        {
            return Err(PolicyError::UnexpectedTransition);
        }
        let subject = || match event.subjects.as_slice() {
            [subject] => Ok(*subject),
            _ => Err(PolicyError::UnexpectedTransition),
        };
        let actor = event.actor;
        let action = match event.kind {
            PolicyEventKind::MemberAdded => GroupAction::Add {
                actor,
                member_keys: event
                    .subjects
                    .iter()
                    .map(|subject| next.keys_of(subject).cloned())
                    .collect::<Option<Vec<_>>>()
                    .ok_or(PolicyError::UnexpectedTransition)?,
            },
            PolicyEventKind::MemberRemoved => GroupAction::Remove {
                actor,
                subject: subject()?,
            },
            PolicyEventKind::MemberLeft => {
                let departing = subject()?;
                let committer = next
                    .admins
                    .iter()
                    .find(|identity| **identity != departing)
                    .copied()
                    .ok_or(PolicyError::UnexpectedTransition)?;
                GroupAction::Leave {
                    actor: departing,
                    committer,
                }
            }
            PolicyEventKind::AdminPromoted => GroupAction::Promote {
                actor,
                subject: subject()?,
            },
            PolicyEventKind::AdminDemoted => GroupAction::Demote {
                actor,
                subject: subject()?,
            },
            PolicyEventKind::NameChanged => GroupAction::Rename {
                actor,
                name: next.name.clone(),
            },
            PolicyEventKind::MeshChanged => GroupAction::SetMesh {
                actor,
                enabled: next.mesh_enabled,
            },
            PolicyEventKind::RelayChanged => GroupAction::SetRelay {
                actor,
                relay_url: next.relay_url.clone(),
            },
            PolicyEventKind::Dissolved => GroupAction::Dissolve { actor },
        };
        let (expected, expected_event) = self.apply(&action)?;
        if expected != *next || expected_event != *event {
            return Err(PolicyError::UnexpectedTransition);
        }
        Ok(())
    }

    pub(crate) fn can_invite(
        &self,
        actor: SigningPublicKey,
        subject: SigningPublicKey,
    ) -> Result<(), PolicyError> {
        self.validate_invariants()?;
        self.require_admin(&actor)?;
        if self.dissolved || self.members.len() >= MAX_GROUP_MEMBERS || self.has_member(&subject) {
            return Err(PolicyError::InvalidRoster);
        }
        Ok(())
    }

    pub(super) fn to_proto(&self) -> proto::PigeonGroupPolicy {
        proto::PigeonGroupPolicy {
            protocol_version: self.protocol_version,
            policy_version: self.policy_version,
            group_id: self.group_id.as_bytes().to_vec(),
            owner_identity: self.owner.to_vec(),
            admin_identities: self
                .admins
                .iter()
                .map(|identity| identity.to_vec())
                .collect(),
            name: self.name.clone(),
            relay_url: self.relay_url.clone(),
            coordination_id: self.coordination_id.to_vec(),
            mesh_enabled: self.mesh_enabled,
            revision: self.revision,
            dissolved: self.dissolved,
            coordinator_public_key: self.coordinator_public_key.to_vec(),
            members: self
                .member_keys
                .iter()
                .map(|keys| proto::PolicyMember {
                    member_identity: keys.member_identity().to_vec(),
                    capability_public_key: keys.capability_public_key().to_vec(),
                    recovery_public_key: keys.recovery_public_key().to_vec(),
                    binding_signature: keys.binding_signature().to_vec(),
                })
                .collect(),
        }
    }

    pub(super) fn validate_invariants(&self) -> Result<(), PolicyError> {
        if self.protocol_version != PROTOCOL_VERSION || self.policy_version != POLICY_VERSION {
            return Err(PolicyError::UnsupportedVersion);
        }
        if self.members.len() < MIN_GROUP_MEMBERS
            || self.members.len() > MAX_GROUP_MEMBERS
            || !is_sorted_unique(&self.members)
            || !is_sorted_unique(&self.admins)
            || self.member_keys.len() != self.members.len()
            || self
                .member_keys
                .iter()
                .map(GroupMemberKeys::member_identity)
                .ne(self.members.iter().copied())
            || !self.has_member(&self.owner)
            || !self.has_admin(&self.owner)
            || self.admins.iter().any(|admin| !self.has_member(admin))
        {
            return Err(PolicyError::InvalidRoster);
        }
        if self
            .member_keys
            .iter()
            .any(|keys| keys.verify(self.owner, self.group_id).is_err())
            || !is_unique_keys(
                self.member_keys
                    .iter()
                    .map(GroupMemberKeys::capability_public_key),
            )
            || !is_unique_keys(
                self.member_keys
                    .iter()
                    .map(GroupMemberKeys::recovery_public_key),
            )
        {
            return Err(PolicyError::InvalidRoster);
        }
        validate_name(&self.name)?;
        validate_relay(&self.relay_url)?;
        Ok(())
    }

    fn require_owner(&self, actor: &SigningPublicKey) -> Result<(), PolicyError> {
        (actor == &self.owner)
            .then_some(())
            .ok_or(PolicyError::Unauthorized)
    }

    pub(super) fn require_admin(&self, actor: &SigningPublicKey) -> Result<(), PolicyError> {
        self.has_admin(actor)
            .then_some(())
            .ok_or(PolicyError::Unauthorized)
    }

    fn has_member(&self, identity: &SigningPublicKey) -> bool {
        self.members.binary_search(identity).is_ok()
    }

    fn has_admin(&self, identity: &SigningPublicKey) -> bool {
        self.admins.binary_search(identity).is_ok()
    }

    pub(super) fn keys_of(&self, identity: &SigningPublicKey) -> Option<&GroupMemberKeys> {
        self.member_keys
            .binary_search_by_key(identity, GroupMemberKeys::member_identity)
            .ok()
            .map(|index| &self.member_keys[index])
    }
}

pub fn validate_transition(
    prior: &PigeonGroupPolicy,
    next: &PigeonGroupPolicy,
    action: &GroupAction,
) -> Result<PolicyEvent, PolicyError> {
    prior.validate_invariants()?;
    next.validate_invariants()?;
    if next.revision
        != prior
            .revision
            .checked_add(1)
            .ok_or(PolicyError::InvalidRevision)?
    {
        return Err(PolicyError::InvalidRevision);
    }
    let (expected, event) = transition_body(prior, action)?;
    if &expected == next {
        Ok(event)
    } else {
        Err(PolicyError::UnexpectedTransition)
    }
}

pub(super) fn transition_body(
    prior: &PigeonGroupPolicy,
    action: &GroupAction,
) -> Result<(PigeonGroupPolicy, PolicyEvent), PolicyError> {
    if prior.dissolved {
        return Err(PolicyError::Terminal);
    }
    prior.validate_invariants()?;
    let mut next = prior.clone();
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
                keys.verify(prior.owner, prior.group_id)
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
            if actor == subject || *subject == prior.owner || !prior.has_member(subject) {
                return Err(PolicyError::Unauthorized);
            }
            require_can_shrink(&next)?;
            remove_identity(&mut next.members, subject);
            remove_identity(&mut next.admins, subject);
            remove_member_keys(&mut next.member_keys, subject);
            (PolicyEventKind::MemberRemoved, *actor, vec![*subject])
        }
        GroupAction::Leave { actor, committer } => {
            if *actor == prior.owner
                || actor == committer
                || !prior.has_member(actor)
                || !prior.has_admin(committer)
            {
                return Err(PolicyError::Unauthorized);
            }
            require_can_shrink(&next)?;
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
            if actor == subject || *subject == prior.owner || !prior.has_admin(subject) {
                return Err(PolicyError::Unauthorized);
            }
            remove_identity(&mut next.admins, subject);
            (PolicyEventKind::AdminDemoted, *actor, vec![*subject])
        }
        GroupAction::Rename { actor, name } => {
            prior.require_owner(actor)?;
            if &prior.name == name {
                return Err(PolicyError::NoChange);
            }
            next.name = name.clone();
            (PolicyEventKind::NameChanged, *actor, Vec::new())
        }
        GroupAction::SetMesh { actor, enabled } => {
            prior.require_owner(actor)?;
            if prior.mesh_enabled == *enabled {
                return Err(PolicyError::NoChange);
            }
            next.mesh_enabled = *enabled;
            (PolicyEventKind::MeshChanged, *actor, Vec::new())
        }
        GroupAction::SetRelay { actor, relay_url } => {
            prior.require_owner(actor)?;
            if &prior.relay_url == relay_url {
                return Err(PolicyError::NoChange);
            }
            next.relay_url = relay_url.clone();
            (PolicyEventKind::RelayChanged, *actor, Vec::new())
        }
        GroupAction::Dissolve { actor } => {
            prior.require_owner(actor)?;
            next.dissolved = true;
            (PolicyEventKind::Dissolved, *actor, Vec::new())
        }
    };
    next.revision = prior
        .revision
        .checked_add(1)
        .ok_or(PolicyError::InvalidRevision)?;
    next.validate_invariants()?;
    let event = PolicyEvent {
        kind,
        actor,
        subjects,
        revision: next.revision,
    };
    Ok((next, event))
}

fn require_can_shrink(policy: &PigeonGroupPolicy) -> Result<(), PolicyError> {
    (policy.members.len() > MIN_GROUP_MEMBERS)
        .then_some(())
        .ok_or(PolicyError::InvalidRoster)
}

pub(super) fn validate_name(name: &str) -> Result<(), PolicyError> {
    let normalized: String = name.nfc().collect();
    let has_noncanonical_whitespace = name
        .chars()
        .any(|character| character.is_whitespace() && character != ' ')
        || name.contains("  ");
    let has_disallowed_category = name.chars().any(|character| {
        matches!(
            get_general_category(character),
            GeneralCategory::Control | GeneralCategory::Format
        )
    });
    if name.is_empty()
        || name.len() > MAX_GROUP_NAME_BYTES
        || name.chars().count() > MAX_GROUP_NAME_SCALARS
        || name != normalized
        || name.trim() != name
        || has_noncanonical_whitespace
        || has_disallowed_category
    {
        Err(PolicyError::InvalidName)
    } else {
        Ok(())
    }
}

pub(super) fn validate_relay(relay: &str) -> Result<(), PolicyError> {
    if relay.len() > 2048 || !(relay.starts_with("https://") || relay.starts_with("wss://")) {
        Err(PolicyError::InvalidRelay)
    } else {
        Ok(())
    }
}

pub(super) fn is_sorted_unique(identities: &[SigningPublicKey]) -> bool {
    identities.windows(2).all(|pair| pair[0] < pair[1])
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

fn is_unique_keys(keys: impl Iterator<Item = SigningPublicKey>) -> bool {
    let mut keys = keys.collect::<Vec<_>>();
    keys.sort_unstable();
    is_sorted_unique(&keys)
}

pub(super) fn difference(
    left: &[SigningPublicKey],
    right: &[SigningPublicKey],
) -> Vec<SigningPublicKey> {
    left.iter()
        .filter(|identity| right.binary_search(identity).is_err())
        .copied()
        .collect()
}

pub(super) fn identities(values: Vec<Vec<u8>>) -> Result<Vec<SigningPublicKey>, PolicyError> {
    values
        .into_iter()
        .map(|value| SigningPublicKey::from_bytes(&value).map_err(|_| PolicyError::Malformed))
        .collect()
}

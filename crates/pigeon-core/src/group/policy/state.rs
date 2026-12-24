use prost::Message;
use sha2::{Digest, Sha256};

use super::persons::GroupPersons;
use super::transitions::{
    difference, identities, is_sorted_unique, transition_body, validate_name, validate_relay,
    validate_transition,
};
use super::{DEVICES_VERSION, MIN_GROUP_MEMBERS, PROTOCOL_VERSION, PigeonGroupPolicy, PolicyError};
use crate::directory::{DeviceEvidence, PersonId};
use crate::group::{
    CoordinatorBinding, GroupAction, GroupId, PolicyEvent, PolicyEventKind, RecoveryCertificate,
};
use crate::identity::{GroupMemberKeys, MemberId, Signature, SigningPublicKey};
use crate::wire::{MAX_GROUP_MEMBERS, MAX_MLS_OBJECT_BYTES, decode_bounded, fixed, proto};

impl PigeonGroupPolicy {
    pub(crate) fn validate_draft(
        owner: SigningPublicKey,
        mut additional_members: Vec<SigningPublicKey>,
        name: &str,
        relay_url: &str,
    ) -> Result<(), PolicyError> {
        additional_members.push(owner);
        additional_members.sort_unstable();
        if additional_members.len() < MIN_GROUP_MEMBERS
            || additional_members.len() > MAX_GROUP_MEMBERS
            || !is_sorted_unique(&additional_members)
        {
            return Err(PolicyError::InvalidRoster);
        }
        validate_name(name)?;
        validate_relay(relay_url)?;
        Ok(())
    }

    pub fn new(
        group_id: GroupId,
        owner: SigningPublicKey,
        mut member_keys: Vec<GroupMemberKeys>,
        name: impl Into<String>,
        relay_url: impl Into<String>,
        coordinator: CoordinatorBinding,
    ) -> Result<Self, PolicyError> {
        member_keys.sort_unstable_by_key(GroupMemberKeys::member_identity);
        let members = member_keys
            .iter()
            .map(GroupMemberKeys::member_identity)
            .collect();
        let policy = Self {
            protocol_version: PROTOCOL_VERSION,
            policy_version: DEVICES_VERSION,
            group_id,
            founder: owner,
            admins: vec![owner],
            members,
            member_keys,
            name: name.into(),
            relay_url: relay_url.into(),
            coordination_id: coordinator.coordination_id,
            coordinator_public_key: coordinator.public_key,
            mesh_enabled: false,
            revision: 0,
            dissolved: false,
            persons: None,
        };
        policy.validate_invariants()?;
        Ok(policy)
    }

    /// This new group as one of persons: version 6 if `directory` is that of linked
    /// people, or else version 5. `lists` says whose the devices are that belong to
    /// someone with an account or linked devices.
    pub(crate) fn of_persons(
        mut self,
        directory: &str,
        lists: &[DeviceEvidence],
    ) -> Result<Self, PolicyError> {
        let devices = self.members.iter().map(MemberId::of).collect();
        let owner = MemberId::of(&self.founder);
        let persons = GroupPersons::found(directory, owner, &devices, lists)?;
        self.policy_version = persons.policy_version();
        self.admins = admin_devices(&persons, &self.members);
        self.persons = Some(persons);
        self.validate_invariants()?;
        Ok(self)
    }

    pub fn apply(&self, action: &GroupAction) -> Result<(Self, PolicyEvent), PolicyError> {
        transition_body(self, action)
    }

    pub fn encode(&self) -> Vec<u8> {
        self.to_proto().encode_to_vec()
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, PolicyError> {
        let encoded: proto::PigeonGroupPolicy = decode_bounded(
            bytes,
            MAX_MLS_OBJECT_BYTES,
            PolicyError::Malformed,
            PolicyError::Malformed,
        )?;
        let group_id = GroupId::from_bytes(fixed(&encoded.group_id, PolicyError::Malformed)?);
        let owner = SigningPublicKey::from_bytes(&encoded.owner_identity)
            .map_err(|_| PolicyError::Malformed)?;
        let member_keys = encoded
            .members
            .iter()
            .map(|member| policy_member_keys(group_id, owner, member))
            .collect::<Result<Vec<_>, _>>()?;
        let policy = Self {
            protocol_version: encoded.protocol_version,
            policy_version: encoded.policy_version,
            group_id,
            founder: owner,
            admins: identities(encoded.admin_identities)?,
            members: member_keys
                .iter()
                .map(GroupMemberKeys::member_identity)
                .collect(),
            member_keys,
            name: encoded.name,
            relay_url: encoded.relay_url,
            coordination_id: fixed(&encoded.coordination_id, PolicyError::Malformed)?,
            coordinator_public_key: SigningPublicKey::from_bytes(&encoded.coordinator_public_key)
                .map_err(|_| PolicyError::Malformed)?,
            mesh_enabled: encoded.mesh_enabled,
            revision: encoded.revision,
            dissolved: encoded.dissolved,
            persons: encoded
                .persons
                .as_ref()
                .map(GroupPersons::from_proto)
                .transpose()?,
        };
        policy.validate_invariants()?;
        Ok(policy)
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn group_id(&self) -> GroupId {
        self.group_id
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// The device that made the group, whom every member's keys are signed
    /// for. It says nothing about who the owner is now: see [`Self::is_owner`].
    pub fn founder(&self) -> SigningPublicKey {
        self.founder
    }

    /// The owner, or in a version 5 or 6 group the first device they have in it. The
    /// founder stands for an owner who has none for a while.
    pub fn owner(&self) -> SigningPublicKey {
        let own = |member: &&SigningPublicKey| self.is_owner(**member);
        self.members
            .iter()
            .find(own)
            .copied()
            .unwrap_or(self.founder)
    }

    pub fn is_owner(&self, identity: SigningPublicKey) -> bool {
        match &self.persons {
            Some(persons) => persons.person_of(&MemberId::of(&identity)) == Some(persons.owner()),
            None => identity == self.founder,
        }
    }

    pub(crate) fn has_same_owner(&self, other: &Self) -> bool {
        let owner = |policy: &Self| policy.persons.as_ref().map(GroupPersons::owner);
        owner(self) == owner(other)
    }

    /// Who is in a version 5 or 6 group.
    pub(crate) fn persons(&self) -> Option<&GroupPersons> {
        self.persons.as_ref()
    }

    /// The directory of the persons here, or empty in a group of devices.
    pub(crate) fn directory(&self) -> &str {
        self.persons.as_ref().map_or("", GroupPersons::directory)
    }

    /// The person `identity` belongs to: in a version 4 group, that device.
    pub fn person_of(&self, identity: SigningPublicKey) -> Option<PersonId> {
        let device = MemberId::of(&identity);
        match &self.persons {
            Some(persons) => persons.person_of(&device),
            None => self
                .members
                .contains(&identity)
                .then_some(PersonId::Device(device)),
        }
    }

    pub fn relay_url(&self) -> &str {
        &self.relay_url
    }

    pub fn coordination_id(&self) -> [u8; 32] {
        self.coordination_id
    }

    pub fn coordinator_public_key(&self) -> SigningPublicKey {
        self.coordinator_public_key
    }

    /// Whether an older version let this group use nearby links. It changes
    /// nothing, but it is part of the authenticated policy, so it is kept.
    #[doc(hidden)]
    pub fn mesh_enabled(&self) -> bool {
        self.mesh_enabled
    }

    pub fn dissolved(&self) -> bool {
        self.dissolved
    }

    pub(crate) fn authenticate_candidate(
        &self,
        candidate: &Self,
        actor: SigningPublicKey,
        lists: &[DeviceEvidence],
    ) -> Result<PolicyEvent, PolicyError> {
        if self.persons.is_some() {
            let action = self.action_between(candidate, actor, lists)?;
            return validate_transition(self, candidate, &action);
        }
        let added_members = difference(&candidate.members, &self.members);
        let removed_members = difference(&self.members, &candidate.members);
        let added_admins = difference(&candidate.admins, &self.admins);
        let removed_admins = difference(&self.admins, &candidate.admins);
        let action = if !added_members.is_empty() && removed_members.is_empty() {
            GroupAction::Add {
                actor,
                member_keys: candidate
                    .member_keys
                    .iter()
                    .filter(|keys| added_members.contains(&keys.member_identity()))
                    .cloned()
                    .collect(),
            }
        } else if removed_members.len() == 1 && added_members.is_empty() {
            GroupAction::Remove {
                actor,
                subject: removed_members[0],
            }
        } else if added_admins.len() == 1 && removed_admins.is_empty() {
            GroupAction::Promote {
                actor,
                subject: added_admins[0],
            }
        } else if removed_admins.len() == 1 && added_admins.is_empty() {
            GroupAction::Demote {
                actor,
                subject: removed_admins[0],
            }
        } else if self.name != candidate.name {
            GroupAction::Rename {
                actor,
                name: candidate.name.clone(),
            }
        } else if self.mesh_enabled != candidate.mesh_enabled {
            GroupAction::SetMesh {
                actor,
                enabled: candidate.mesh_enabled,
            }
        } else if self.relay_url != candidate.relay_url {
            GroupAction::SetRelay {
                actor,
                relay_url: candidate.relay_url.clone(),
            }
        } else if !self.dissolved && candidate.dissolved {
            GroupAction::Dissolve { actor }
        } else {
            return Err(PolicyError::UnexpectedTransition);
        };
        validate_transition(self, candidate, &action)
    }

    pub(crate) fn authenticate_action(
        &self,
        candidate: &Self,
        action: &GroupAction,
    ) -> Result<PolicyEvent, PolicyError> {
        validate_transition(self, candidate, action)
    }

    pub(crate) fn recover(
        &self,
        candidate: &Self,
        actor: SigningPublicKey,
        certificate: &RecoveryCertificate,
    ) -> Result<PolicyEvent, PolicyError> {
        self.validate_invariants()?;
        candidate.validate_invariants()?;
        self.require_admin(&actor)?;
        let proposal = certificate.proposal();
        if proposal.group_id() != *self.group_id.as_bytes()
            || candidate.group_id != self.group_id
            || candidate.founder != self.founder
            || candidate.persons != self.persons
            || candidate.admins != self.admins
            || candidate.members != self.members
            || candidate.member_keys != self.member_keys
            || candidate.name != self.name
            || candidate.mesh_enabled != self.mesh_enabled
            || candidate.dissolved != self.dissolved
            || candidate.revision
                != self
                    .revision
                    .checked_add(1)
                    .ok_or(PolicyError::InvalidRevision)?
            || candidate.relay_url != proposal.replacement_relay_url()
            || candidate.coordination_id != proposal.replacement().coordination_id
            || candidate.coordinator_public_key != proposal.replacement().public_key
        {
            return Err(PolicyError::UnexpectedTransition);
        }
        Ok(PolicyEvent {
            kind: PolicyEventKind::RelayChanged,
            actor,
            subjects: Vec::new(),
            removed: Vec::new(),
            person: None,
            revision: candidate.revision,
        })
    }

    pub(crate) fn recovered_policy(
        &self,
        actor: SigningPublicKey,
        certificate: &RecoveryCertificate,
    ) -> Result<(Self, PolicyEvent), PolicyError> {
        self.require_admin(&actor)?;
        let mut candidate = self.clone();
        candidate.relay_url = certificate.proposal().replacement_relay_url().to_owned();
        candidate.coordination_id = certificate.proposal().replacement().coordination_id;
        candidate.coordinator_public_key = certificate.proposal().replacement().public_key;
        candidate.revision = self
            .revision
            .checked_add(1)
            .ok_or(PolicyError::InvalidRevision)?;
        let event = self.recover(&candidate, actor, certificate)?;
        Ok((candidate, event))
    }

    pub(crate) fn can_leave(&self, actor: SigningPublicKey) -> Result<(), PolicyError> {
        let committers = if self.lacks_admins() {
            &self.members
        } else {
            &self.admins
        };
        let committer = committers
            .iter()
            .copied()
            .find(|member| self.person_of(*member) != self.person_of(actor))
            .ok_or(PolicyError::InvalidRoster)?;
        self.apply(&GroupAction::Leave { actor, committer })
            .map(|_| ())
    }

    pub fn members(&self) -> &[SigningPublicKey] {
        &self.members
    }

    pub fn admins(&self) -> &[SigningPublicKey] {
        &self.admins
    }

    pub fn is_admin(&self, identity: SigningPublicKey) -> bool {
        self.admins.binary_search(&identity).is_ok()
    }

    pub(crate) fn can_endorse_recovery(&self, identity: SigningPublicKey) -> bool {
        self.recovery_endorsers().contains(&identity)
    }

    /// The devices that may endorse a recovery: those of the admins other than
    /// the owner, or the owner's when there is no other admin.
    pub(crate) fn recovery_endorsers(&self) -> Vec<SigningPublicKey> {
        let (owners, others): (Vec<_>, Vec<_>) =
            self.admins.iter().partition(|admin| self.is_owner(**admin));
        if others.is_empty() { owners } else { others }
    }

    pub fn member_capability_key(&self, identity: SigningPublicKey) -> Option<SigningPublicKey> {
        self.keys_of(&identity)
            .map(GroupMemberKeys::capability_public_key)
    }

    pub fn member_recovery_key(&self, identity: SigningPublicKey) -> Option<SigningPublicKey> {
        self.keys_of(&identity)
            .map(GroupMemberKeys::recovery_public_key)
    }

    pub fn policy_hash(&self) -> [u8; 32] {
        Sha256::digest(self.encode()).into()
    }

    pub fn roster_hash(&self) -> [u8; 32] {
        let mut hasher = Sha256::new();
        hasher.update(b"pigeon.group.roster.v1");
        hasher.update((self.members.len() as u32).to_be_bytes());
        for member in &self.members {
            hasher.update(member.as_bytes());
        }
        hasher.finalize().into()
    }
}

/// The devices in `members`, which is sorted, of the admins of a version 5
/// or 6 group.
pub(super) fn admin_devices(
    persons: &GroupPersons,
    members: &[SigningPublicKey],
) -> Vec<SigningPublicKey> {
    let is_admin = |member: &&SigningPublicKey| {
        persons
            .person_of(&MemberId::of(member))
            .is_some_and(|person| persons.is_admin(&person))
    };
    members.iter().filter(is_admin).copied().collect()
}

fn policy_member_keys(
    group_id: GroupId,
    owner: SigningPublicKey,
    member: &proto::PolicyMember,
) -> Result<GroupMemberKeys, PolicyError> {
    let key =
        |bytes: &[u8]| SigningPublicKey::from_bytes(bytes).map_err(|_| PolicyError::Malformed);
    Ok(GroupMemberKeys::from_parts(
        group_id,
        owner,
        key(&member.member_identity)?,
        key(&member.capability_public_key)?,
        key(&member.recovery_public_key)?,
        Signature::from_bytes(&member.binding_signature).map_err(|_| PolicyError::Malformed)?,
    ))
}

//! The policy as it rides in the MLS group context: members named by
//! [`MemberId`], their keys left in their leaves.
//!
//! OpenMLS keeps a copy of the group context for the current epoch and each
//! retained past epoch, so the context holds only what the leaves cannot.

use std::collections::BTreeMap;

use prost::Message;

use super::persons::GroupPersons;
use super::state::admin_devices;
use super::{PigeonGroupPolicy, PolicyError};
use crate::directory::PersonId;
use crate::group::GroupId;
use crate::identity::{GroupMemberKeys, MemberId, MlsLeafBinding, SigningPublicKey};
use crate::wire::{MAX_MLS_OBJECT_BYTES, decode_bounded, fixed, proto};

impl PigeonGroupPolicy {
    pub(crate) fn context_encoding(&self) -> Vec<u8> {
        let ids = |identities: &[SigningPublicKey]| {
            if self.persons.is_some() {
                return Vec::new();
            }
            identities
                .iter()
                .map(|identity| MemberId::of(identity).as_bytes().to_vec())
                .collect()
        };
        proto::GroupPolicyContext {
            protocol_version: self.protocol_version,
            policy_version: self.policy_version,
            group_id: self.group_id.as_bytes().to_vec(),
            owner_member_id: match self.persons {
                Some(_) => Vec::new(),
                None => MemberId::of(&self.founder).as_bytes().to_vec(),
            },
            admin_member_ids: ids(&self.admins),
            member_ids: ids(&self.members),
            name: self.name.clone(),
            relay_url: self.relay_url.clone(),
            coordination_id: self.coordination_id.to_vec(),
            mesh_enabled: self.mesh_enabled,
            revision: self.revision,
            dissolved: self.dissolved,
            coordinator_public_key: self.coordinator_public_key.to_vec(),
            persons: self.persons.as_ref().map(GroupPersons::to_proto),
            founder_identity: match self.persons {
                Some(_) => self.founder.to_vec(),
                None => Vec::new(),
            },
        }
        .encode_to_vec()
    }

    /// Rebuilds the full policy from its context encoding and the verified
    /// leaf bindings of the tree it belongs to. Every listed member must have
    /// exactly one leaf; leaves the context does not list are ignored here and
    /// refused by the caller's roster check.
    pub(crate) fn from_context(
        bytes: &[u8],
        leaves: &BTreeMap<MemberId, MlsLeafBinding>,
    ) -> Result<Self, PolicyError> {
        let context: proto::GroupPolicyContext = decode_bounded(
            bytes,
            MAX_MLS_OBJECT_BYTES,
            PolicyError::Malformed,
            PolicyError::Malformed,
        )?;
        let leaf = |id: &[u8]| {
            MemberId::from_bytes(id)
                .ok()
                .and_then(|id| leaves.get(&id))
                .ok_or(PolicyError::InvalidRoster)
        };
        let group_id = GroupId::from_bytes(fixed(&context.group_id, PolicyError::Malformed)?);
        let persons = context
            .persons
            .as_ref()
            .map(GroupPersons::from_proto)
            .transpose()?;
        let founder = match persons {
            Some(_) => SigningPublicKey::from_bytes(&context.founder_identity)
                .map_err(|_| PolicyError::Malformed)?,
            None => leaf(&context.owner_member_id)?.root_public_key(),
        };
        let member_ids = match &persons {
            Some(persons) => {
                require_claimed_accounts(persons, leaves)?;
                persons
                    .iter()
                    .flat_map(|(_, person)| person.devices())
                    .map(|device| device.as_bytes().to_vec())
                    .collect()
            }
            None => context.member_ids,
        };
        let mut member_keys = member_ids
            .iter()
            .map(|id| {
                leaf(id).and_then(|binding| {
                    binding
                        .member_keys(group_id, founder)
                        .ok_or(PolicyError::InvalidRoster)
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        if persons.is_some() {
            member_keys.sort_unstable_by_key(GroupMemberKeys::member_identity);
        }
        let members: Vec<_> = member_keys
            .iter()
            .map(GroupMemberKeys::member_identity)
            .collect();
        let admins = match &persons {
            Some(persons) => admin_devices(persons, &members),
            None => context
                .admin_member_ids
                .iter()
                .map(|id| leaf(id).map(MlsLeafBinding::root_public_key))
                .collect::<Result<_, _>>()?,
        };
        let policy = Self {
            protocol_version: context.protocol_version,
            policy_version: context.policy_version,
            group_id,
            founder,
            admins,
            members,
            member_keys,
            name: context.name,
            relay_url: context.relay_url,
            coordination_id: fixed(&context.coordination_id, PolicyError::Malformed)?,
            coordinator_public_key: SigningPublicKey::from_bytes(&context.coordinator_public_key)
                .map_err(|_| PolicyError::Malformed)?,
            mesh_enabled: context.mesh_enabled,
            revision: context.revision,
            dissolved: context.dissolved,
            persons,
        };
        policy.validate_invariants()?;
        Ok(policy)
    }

    /// The root key of the member whose leaf credential is `id`.
    pub(crate) fn member_with_id(&self, id: MemberId) -> Option<SigningPublicKey> {
        self.members
            .iter()
            .copied()
            .find(|member| MemberId::of(member) == id)
    }
}

/// Every device names the account it is listed under itself, in its own leaf. A
/// directory's word alone puts nobody's device under another person.
fn require_claimed_accounts(
    persons: &GroupPersons,
    leaves: &BTreeMap<MemberId, MlsLeafBinding>,
) -> Result<(), PolicyError> {
    let is_claimed = persons.iter().all(|(id, person)| {
        person.devices().iter().all(|device| {
            let claimed = leaves.get(device).map(MlsLeafBinding::person);
            match id {
                PersonId::Account(digest) => claimed == Some(Some(*digest)),
                PersonId::Device(_) => claimed == Some(None),
            }
        })
    });
    is_claimed.then_some(()).ok_or(PolicyError::InvalidRoster)
}

use openmls::prelude::KeyPackage;
use prost::Message;

use super::super::{
    IdentityPurpose, LeafSupport, MemberId, MlsLeafBinding, ReservedKeyPackage, SecureIdentity,
    Signature, SigningPublicKey,
};
use crate::Error;
use crate::directory::SpokenDevices;
use crate::group::GroupId;
use crate::storage::TransactionalOpenMlsStorage;
use crate::wire::{MAX_MLS_OBJECT_BYTES, check_version, decode_bounded, fixed, proto};

const MEMBER_KEYS_VERSION: u32 = 2;
const JOIN_MATERIAL_VERSION: u32 = 2;
const MEMBER_KEYS_DOMAIN: &[u8] = b"pigeon.identity.group-member-keys.v2";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupMemberKeys {
    group_id: GroupId,
    intended_creator: SigningPublicKey,
    member_identity: SigningPublicKey,
    capability_public_key: SigningPublicKey,
    recovery_public_key: SigningPublicKey,
    binding_signature: Signature,
}

impl GroupMemberKeys {
    pub fn issue(
        identity: &impl SecureIdentity,
        intended_creator: SigningPublicKey,
        group_id: GroupId,
    ) -> Result<Self, Error> {
        let member_identity = identity.ensure_public_key(IdentityPurpose::Root)?;
        let capability_public_key =
            identity.ensure_public_key(IdentityPurpose::GroupCapability(*group_id.as_bytes()))?;
        let recovery_public_key =
            identity.ensure_public_key(IdentityPurpose::GroupRecovery(*group_id.as_bytes()))?;
        let binding_signature = identity.sign(
            IdentityPurpose::Root,
            &member_keys_transcript(
                group_id,
                intended_creator,
                member_identity,
                capability_public_key,
                recovery_public_key,
            ),
        )?;
        Ok(Self {
            group_id,
            intended_creator,
            member_identity,
            capability_public_key,
            recovery_public_key,
            binding_signature,
        })
    }

    pub fn verify(
        &self,
        intended_creator: SigningPublicKey,
        group_id: GroupId,
    ) -> Result<(), Error> {
        if self.intended_creator != intended_creator || self.group_id != group_id {
            return Err(Error::InvalidSignature);
        }
        self.member_identity.verify(
            &member_keys_transcript(
                self.group_id,
                self.intended_creator,
                self.member_identity,
                self.capability_public_key,
                self.recovery_public_key,
            ),
            &self.binding_signature,
        )
    }

    pub fn member_identity(&self) -> SigningPublicKey {
        self.member_identity
    }

    pub fn group_id(&self) -> GroupId {
        self.group_id
    }

    pub fn intended_creator(&self) -> SigningPublicKey {
        self.intended_creator
    }

    pub fn capability_public_key(&self) -> SigningPublicKey {
        self.capability_public_key
    }

    pub fn recovery_public_key(&self) -> SigningPublicKey {
        self.recovery_public_key
    }

    pub(crate) fn from_parts(
        group_id: GroupId,
        intended_creator: SigningPublicKey,
        member_identity: SigningPublicKey,
        capability_public_key: SigningPublicKey,
        recovery_public_key: SigningPublicKey,
        binding_signature: Signature,
    ) -> Self {
        Self {
            group_id,
            intended_creator,
            member_identity,
            capability_public_key,
            recovery_public_key,
            binding_signature,
        }
    }

    pub(crate) fn binding_signature(&self) -> Signature {
        self.binding_signature
    }

    pub(crate) fn to_proto(&self) -> proto::GroupMemberKeys {
        proto::GroupMemberKeys {
            version: MEMBER_KEYS_VERSION,
            group_id: self.group_id.as_bytes().to_vec(),
            intended_creator: self.intended_creator.to_vec(),
            member_identity: self.member_identity.to_vec(),
            capability_public_key: self.capability_public_key.to_vec(),
            recovery_public_key: self.recovery_public_key.to_vec(),
            binding_signature: self.binding_signature.to_vec(),
        }
    }

    pub(crate) fn from_proto(keys: proto::GroupMemberKeys) -> Result<Self, Error> {
        check_version("group member keys", keys.version, MEMBER_KEYS_VERSION)?;
        Ok(Self {
            group_id: GroupId::from_bytes(fixed(&keys.group_id, Error::InvalidKey)?),
            intended_creator: SigningPublicKey::from_bytes(&keys.intended_creator)?,
            member_identity: SigningPublicKey::from_bytes(&keys.member_identity)?,
            capability_public_key: SigningPublicKey::from_bytes(&keys.capability_public_key)?,
            recovery_public_key: SigningPublicKey::from_bytes(&keys.recovery_public_key)?,
            binding_signature: Signature::from_bytes(&keys.binding_signature)?,
        })
    }
}

#[derive(Clone, Debug)]
pub struct GroupJoinMaterial {
    group_id: GroupId,
    coordination_id: [u8; 32],
    key_package: ReservedKeyPackage,
    member_keys: GroupMemberKeys,
    signed_list: Vec<u8>,
    linked_devices: Vec<u8>,
}

impl GroupJoinMaterial {
    pub fn issue(
        identity: &impl SecureIdentity,
        intended_creator: SigningPublicKey,
        group_id: GroupId,
        coordination_id: [u8; 32],
        storage: &mut TransactionalOpenMlsStorage,
    ) -> Result<Self, Error> {
        Self::issue_for(
            identity,
            intended_creator,
            intended_creator,
            group_id,
            coordination_id,
            storage,
        )
    }

    pub fn issue_for(
        identity: &impl SecureIdentity,
        intended_consumer: SigningPublicKey,
        intended_creator: SigningPublicKey,
        group_id: GroupId,
        coordination_id: [u8; 32],
        storage: &mut TransactionalOpenMlsStorage,
    ) -> Result<Self, Error> {
        Self::issue_with(
            identity,
            intended_consumer,
            intended_creator,
            group_id,
            coordination_id,
            LeafSupport::Devices,
            storage,
        )
    }

    /// Like [`Self::issue_for`], for the groups `support` names.
    pub(crate) fn issue_with(
        identity: &impl SecureIdentity,
        intended_consumer: SigningPublicKey,
        intended_creator: SigningPublicKey,
        group_id: GroupId,
        coordination_id: [u8; 32],
        support: LeafSupport,
        storage: &mut TransactionalOpenMlsStorage,
    ) -> Result<Self, Error> {
        let member_keys = GroupMemberKeys::issue(identity, intended_creator, group_id)?;
        make_room_for_join_key_package(storage, &member_keys)?;
        Ok(Self {
            group_id,
            coordination_id,
            key_package: ReservedKeyPackage::issue_with(
                identity,
                intended_consumer,
                &member_keys,
                support,
                storage,
            )?,
            member_keys,
            signed_list: Vec::new(),
            linked_devices: Vec::new(),
        })
    }

    pub fn verify_for(
        &self,
        intended_creator: SigningPublicKey,
        group_id: GroupId,
        coordination_id: [u8; 32],
    ) -> Result<(), Error> {
        self.verify_for_requester(
            intended_creator,
            intended_creator,
            group_id,
            coordination_id,
        )
    }

    pub fn verify_for_requester(
        &self,
        intended_consumer: SigningPublicKey,
        intended_creator: SigningPublicKey,
        group_id: GroupId,
        coordination_id: [u8; 32],
    ) -> Result<(), Error> {
        if self.group_id != group_id || self.coordination_id != coordination_id {
            return Err(Error::InvalidSignature);
        }
        let leaf = self.key_package.leaf_binding_for(intended_consumer)?;
        self.member_keys.verify(intended_creator, group_id)?;
        if self.key_package.issuer() != self.member_keys.member_identity
            || leaf.member_keys(group_id, intended_creator).as_ref() != Some(&self.member_keys)
        {
            return Err(Error::InvalidSignature);
        }
        Ok(())
    }

    pub fn member_identity(&self) -> SigningPublicKey {
        self.member_keys.member_identity()
    }

    /// Adds the signed list of the account the member names.
    pub(crate) fn with_list(mut self, signed_list: Vec<u8>) -> Self {
        self.signed_list = signed_list;
        self
    }

    pub(crate) fn with_linked_devices(mut self, said: &SpokenDevices) -> Self {
        self.linked_devices = said.encode();
        self
    }

    /// What the member says of the linked person it names, if it says anything.
    pub(crate) fn linked_devices(&self) -> Result<Option<SpokenDevices>, Error> {
        if self.linked_devices.is_empty() {
            return Ok(None);
        }
        let said = SpokenDevices::verify(&self.linked_devices)?;
        (said.word().by == MemberId::of(&self.member_identity()))
            .then_some(Some(said))
            .ok_or(Error::InvalidSignature)
    }

    /// The same, once it was checked and stored.
    pub(crate) fn kept_linked_devices(&self) -> Result<Option<SpokenDevices>, Error> {
        (!self.linked_devices.is_empty())
            .then(|| SpokenDevices::from_verified(&self.linked_devices))
            .transpose()
            .map_err(|_| Error::Serialization)
    }

    pub(crate) fn signed_list(&self) -> &[u8] {
        &self.signed_list
    }

    /// What this device's KeyPackage says about groups of persons.
    pub(crate) fn support(&self) -> Result<LeafSupport, Error> {
        let key_package = self.key_package.validated_key_package()?;
        let leaf = key_package.leaf_node();
        Ok(LeafSupport::of_leaf(
            leaf.capabilities().extensions(),
            MlsLeafBinding::from_leaf(leaf)?.person(),
        ))
    }

    pub fn capability_public_key(&self) -> SigningPublicKey {
        self.member_keys.capability_public_key()
    }

    pub fn recovery_public_key(&self) -> SigningPublicKey {
        self.member_keys.recovery_public_key()
    }

    pub(crate) fn package_hash(&self) -> [u8; 32] {
        self.key_package.package_hash()
    }

    pub(crate) fn key_package(&self) -> ReservedKeyPackage {
        self.key_package.clone()
    }

    pub fn member_keys(&self) -> GroupMemberKeys {
        self.member_keys.clone()
    }

    /// The relay mailbox of the group it was asked for.
    pub(crate) fn coordination_id(&self) -> [u8; 32] {
        self.coordination_id
    }

    pub fn encode(&self) -> Vec<u8> {
        proto::GroupJoinMaterial {
            version: JOIN_MATERIAL_VERSION,
            group_id: self.group_id.as_bytes().to_vec(),
            coordination_id: self.coordination_id.to_vec(),
            reserved_key_package: self.key_package.encode(),
            member_keys: Some(self.member_keys.to_proto()),
            signed_list: self.signed_list.clone(),
            linked_devices: self.linked_devices.clone(),
        }
        .encode_to_vec()
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, Error> {
        let material: proto::GroupJoinMaterial = decode_bounded(
            bytes,
            MAX_MLS_OBJECT_BYTES,
            Error::ResourceLimit("group join material bytes"),
            Error::MalformedBundle,
        )?;
        check_version(
            "group join material",
            material.version,
            JOIN_MATERIAL_VERSION,
        )?;
        Ok(Self {
            group_id: GroupId::from_bytes(fixed(&material.group_id, Error::InvalidKey)?),
            coordination_id: fixed(&material.coordination_id, Error::InvalidKey)?,
            key_package: ReservedKeyPackage::decode(&material.reserved_key_package)?,
            member_keys: GroupMemberKeys::from_proto(
                material.member_keys.ok_or(Error::MalformedBundle)?,
            )?,
            signed_list: material.signed_list,
            linked_devices: material.linked_devices,
        })
    }
}

/// Unused join KeyPackages this client keeps for one group: enough for many
/// members to ask at once, any of whose requests may be the one an admin uses.
/// Asking again replaces the oldest, and those of one second have no order.
const MAX_JOIN_KEY_PACKAGES_PER_GROUP: usize = 32;
/// Unused join KeyPackages this client keeps in all, about 25 KB each.
const MAX_JOIN_KEY_PACKAGES: usize = 256;

/// Deletes the expired join KeyPackages, then the oldest for the group and the
/// oldest overall, until one more fits. A Welcome to a deleted one cannot be
/// opened, and the admin who sent it adds this client again.
fn make_room_for_join_key_package(
    storage: &TransactionalOpenMlsStorage,
    wanted: &GroupMemberKeys,
) -> Result<(), Error> {
    let mut for_group = Vec::new();
    let mut for_others = Vec::new();
    for key_package in storage.key_packages()? {
        let binding = MlsLeafBinding::from_leaf(key_package.leaf_node())?;
        let Some(keys) = binding.member_keys(wanted.group_id, wanted.intended_creator) else {
            continue;
        };
        if key_package.life_time().validate().is_err() {
            storage.delete_key_package(&key_package)?;
        } else if keys.capability_public_key == wanted.capability_public_key
            && keys
                .verify(wanted.intended_creator, wanted.group_id)
                .is_ok()
        {
            for_group.push(key_package);
        } else {
            for_others.push(key_package);
        }
    }
    let delete_oldest = |key_packages: &mut Vec<KeyPackage>, keep: usize| {
        key_packages.sort_by_key(|key_package| key_package.life_time().not_before());
        let surplus = key_packages.len().saturating_sub(keep);
        key_packages
            .drain(..surplus)
            .try_for_each(|key_package| storage.delete_key_package(&key_package))
    };
    delete_oldest(&mut for_group, MAX_JOIN_KEY_PACKAGES_PER_GROUP - 1)?;
    delete_oldest(&mut for_others, MAX_JOIN_KEY_PACKAGES - 1 - for_group.len())
}

fn member_keys_transcript(
    group_id: GroupId,
    intended_creator: SigningPublicKey,
    member_identity: SigningPublicKey,
    capability_public_key: SigningPublicKey,
    recovery_public_key: SigningPublicKey,
) -> Vec<u8> {
    let mut transcript = Vec::with_capacity(
        MEMBER_KEYS_DOMAIN.len() + 4 + 32 + 4 * crate::identity::SIGNING_PUBLIC_KEY_BYTES,
    );
    transcript.extend_from_slice(MEMBER_KEYS_DOMAIN);
    transcript.extend_from_slice(&MEMBER_KEYS_VERSION.to_be_bytes());
    transcript.extend_from_slice(group_id.as_bytes());
    transcript.extend_from_slice(intended_creator.as_bytes());
    transcript.extend_from_slice(member_identity.as_bytes());
    transcript.extend_from_slice(capability_public_key.as_bytes());
    transcript.extend_from_slice(recovery_public_key.as_bytes());
    transcript
}

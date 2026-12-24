//! The link between an MLS tree and Pigeon's policy: leaf bindings, member
//! ids, and the policy extension in the group context.

use std::collections::BTreeMap;

use openmls::prelude::*;

use crate::Error;
use crate::group::PigeonGroupPolicy;
use crate::identity::{
    LINKED_POLICY_EXTENSION_TYPE_ID, MemberId, MlsLeafBinding, PERSONS_POLICY_EXTENSION_TYPE_ID,
    POLICY_EXTENSION_TYPE_ID, POLICY_EXTENSION_TYPE_IDS, SigningPublicKey, pigeon_extension_types,
    require_ciphersuite,
};

pub(super) fn policy_extensions(
    policy: &PigeonGroupPolicy,
) -> Result<Extensions<GroupContext>, Error> {
    let extension = policy_extension(policy);
    Extensions::try_from(vec![
        Extension::RequiredCapabilities(RequiredCapabilitiesExtension::new(
            &pigeon_extension_types(extension),
            &[],
            &[CredentialType::Basic],
        )),
        Extension::Unknown(extension, UnknownExtension(policy.context_encoding())),
    ])
    .map_err(|_| Error::Serialization)
}

/// Adds a leaf's verified binding to `bindings`, refusing a second leaf for
/// the same member.
pub(super) fn insert_leaf(
    bindings: &mut BTreeMap<MemberId, MlsLeafBinding>,
    leaf: &LeafNode,
) -> Result<(), Error> {
    let binding = MlsLeafBinding::from_leaf(leaf)?;
    if bindings.insert(binding.member_id(), binding).is_some() {
        return Err(Error::InvalidSignature);
    }
    Ok(())
}

pub(super) fn leaf_bindings(group: &MlsGroup) -> Result<BTreeMap<MemberId, MlsLeafBinding>, Error> {
    let mut bindings = BTreeMap::new();
    for member in group.members() {
        let leaf = group
            .public_group()
            .leaf(member.index)
            .ok_or(Error::Mls("missing MLS leaf"))?;
        insert_leaf(&mut bindings, leaf)?;
    }
    Ok(bindings)
}

/// Rebuilds a candidate policy from a group context and the leaf bindings of
/// its tree.
pub(super) fn policy_from_context(
    extensions: &Extensions<GroupContext>,
    bindings: &BTreeMap<MemberId, MlsLeafBinding>,
) -> Result<PigeonGroupPolicy, Error> {
    let mut found = POLICY_EXTENSION_TYPE_IDS
        .into_iter()
        .filter_map(|id| extensions.unknown(id).map(|context| (id, context)));
    let (Some((extension, context)), None) = (found.next(), found.next()) else {
        return Err(Error::InvalidSignature);
    };
    let policy = PigeonGroupPolicy::from_context(&context.0, bindings)?;
    if policy_extension(&policy) != extension {
        return Err(Error::InvalidSignature);
    }
    Ok(policy)
}

/// Each policy version whose groups an older client can't read has its own
/// extension, so OpenMLS keeps that client out.
fn policy_extension(policy: &PigeonGroupPolicy) -> u16 {
    match policy.persons() {
        Some(persons) if persons.are_linked() => LINKED_POLICY_EXTENSION_TYPE_ID,
        Some(_) => PERSONS_POLICY_EXTENSION_TYPE_ID,
        None => POLICY_EXTENSION_TYPE_ID,
    }
}

/// The policy a group's context and tree describe. Every leaf must belong to
/// a listed member, and every listed member must have a leaf.
pub(super) fn group_policy(group: &MlsGroup) -> Result<PigeonGroupPolicy, Error> {
    require_ciphersuite(group.ciphersuite())?;
    let bindings = leaf_bindings(group)?;
    let policy = policy_from_context(group.extensions(), &bindings)?;
    if bindings.len() != policy.members().len() {
        return Err(Error::InvalidSignature);
    }
    Ok(policy)
}

pub(super) fn verify_group_policy(
    group: &MlsGroup,
    policy: &PigeonGroupPolicy,
) -> Result<(), Error> {
    if group_policy(group)? != *policy {
        return Err(Error::InvalidSignature);
    }
    Ok(())
}

pub(super) fn member_index(
    group: &MlsGroup,
    identity: SigningPublicKey,
) -> Result<LeafNodeIndex, Error> {
    let id = MemberId::of(&identity);
    group
        .members()
        .find(|member| MemberId::from_credential(&member.credential).ok() == Some(id))
        .map(|member| member.index)
        .ok_or(Error::InvalidKey)
}

/// The current member whose leaf credential is `credential`.
pub(super) fn credential_member(
    policy: &PigeonGroupPolicy,
    credential: &Credential,
) -> Result<SigningPublicKey, Error> {
    policy
        .member_with_id(MemberId::from_credential(credential)?)
        .ok_or(Error::InvalidSignature)
}

pub(super) fn indexed_member(
    group: &MlsGroup,
    policy: &PigeonGroupPolicy,
    index: LeafNodeIndex,
) -> Result<SigningPublicKey, Error> {
    let member = group
        .members()
        .find(|member| member.index == index)
        .ok_or(Error::InvalidKey)?;
    credential_member(policy, &member.credential)
}

/// Checks that this client's own leaf is `identity`'s.
pub(super) fn require_own_leaf(group: &MlsGroup, identity: SigningPublicKey) -> Result<(), Error> {
    let credential = group.credential().map_err(|_| Error::InvalidKey)?;
    if MemberId::from_credential(credential)? != MemberId::of(&identity) {
        return Err(Error::InvalidSignature);
    }
    Ok(())
}

// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! What a commit of a version 5 group carries to show that a change of a
//! person's devices is theirs or their directory's, and not the admin's idea.

use super::GroupId;
use super::policy::PigeonGroupPolicy;
use crate::Error;
use crate::directory::{GroupList, PinnedDirectory};
use crate::identity::{IdentityPurpose, MemberId, SecureIdentity, Signature, SigningPublicKey};
use crate::wire::proto;

const REJECTION_DOMAIN: &[u8] = b"pigeon.group.device-rejection.v1";

#[derive(Clone, Debug, Default)]
pub(crate) struct ChangeEvidence {
    pub(crate) lists: Vec<GroupList>,
    pub(crate) rejection: Option<DeviceRejection>,
}

impl ChangeEvidence {
    pub(crate) fn encoded_len(&self) -> usize {
        let lists = self.lists.iter().map(|list| list.held().signed().len());
        lists.sum()
    }

    pub(crate) fn of_lists(lists: Vec<GroupList>) -> Self {
        Self {
            lists,
            rejection: None,
        }
    }

    pub(crate) fn of_rejection(rejection: DeviceRejection) -> Self {
        Self {
            lists: Vec::new(),
            rejection: Some(rejection),
        }
    }

    /// Reads what a commit carried. A list is trusted only if `directory` pins
    /// the key that signed it.
    pub(crate) fn from_proto(
        directory: Option<&PinnedDirectory>,
        lists: &[proto::GroupListEvidence],
        rejection: Option<&proto::GroupDeviceRejection>,
    ) -> Result<Self, Error> {
        Ok(Self {
            lists: lists
                .iter()
                .map(|list| read_list(directory, list))
                .collect::<Result<_, _>>()?,
            rejection: rejection.map(DeviceRejection::from_proto).transpose()?,
        })
    }
}

pub(crate) fn list_to_proto(list: &GroupList) -> proto::GroupListEvidence {
    proto::GroupListEvidence {
        signed_list: list.held().signed().to_vec(),
        signer_id: list.signer().to_vec(),
    }
}

pub(crate) fn read_list(
    directory: Option<&PinnedDirectory>,
    list: &proto::GroupListEvidence,
) -> Result<GroupList, Error> {
    let signer = crate::wire::fixed(&list.signer_id, Error::MalformedBundle)?;
    GroupList::read(directory, &list.signed_list, signer).map_err(|_| Error::InvalidSignature)
}

/// A device's signed word that a newer device of its person is not theirs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DeviceRejection {
    by: MemberId,
    device: MemberId,
    signature: Signature,
}

impl DeviceRejection {
    pub(crate) fn sign(
        identity: &impl SecureIdentity,
        group_id: GroupId,
        device: MemberId,
    ) -> Result<Self, Error> {
        let by = MemberId::of(&identity.ensure_public_key(IdentityPurpose::Root)?);
        let signature =
            identity.sign(IdentityPurpose::Root, &transcript(group_id, &by, &device))?;
        Ok(Self {
            by,
            device,
            signature,
        })
    }

    /// The members this names, if it is genuine and both are in the group. The
    /// policy decides whether the one may reject the other.
    pub(crate) fn verify(
        &self,
        policy: &PigeonGroupPolicy,
    ) -> Result<(SigningPublicKey, SigningPublicKey), Error> {
        let member = |id| policy.member_with_id(id).ok_or(Error::InvalidKey);
        let (by, device) = (member(self.by)?, member(self.device)?);
        by.verify(
            &transcript(policy.group_id(), &self.by, &self.device),
            &self.signature,
        )?;
        Ok((by, device))
    }

    /// Whether the policy lets the one reject the other.
    pub(crate) fn is_allowed(&self, policy: &PigeonGroupPolicy) -> bool {
        let person = |id| {
            policy
                .member_with_id(id)
                .and_then(|member| policy.person_of(member))
        };
        let by = person(self.by);
        by.is_some()
            && by == person(self.device)
            && by
                .and_then(|id| policy.persons()?.get(&id))
                .is_some_and(|person| person.is_older(&self.by, &self.device))
    }

    pub(crate) fn to_proto(&self) -> proto::GroupDeviceRejection {
        proto::GroupDeviceRejection {
            rejected_by: self.by.as_bytes().to_vec(),
            member_id: self.device.as_bytes().to_vec(),
            signature: self.signature.to_vec(),
        }
    }

    pub(crate) fn from_proto(rejection: &proto::GroupDeviceRejection) -> Result<Self, Error> {
        Ok(Self {
            by: MemberId::from_bytes(&rejection.rejected_by)?,
            device: MemberId::from_bytes(&rejection.member_id)?,
            signature: Signature::from_bytes(&rejection.signature)?,
        })
    }
}

fn transcript(group_id: GroupId, by: &MemberId, device: &MemberId) -> Vec<u8> {
    [
        REJECTION_DOMAIN,
        group_id.as_bytes(),
        by.as_bytes(),
        device.as_bytes(),
    ]
    .concat()
}

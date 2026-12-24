// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Who may be in a group: its first people, and one member's join material.

use openmls::prelude::KeyPackage;

use crate::Error;
use crate::directory::{DeviceEvidence, LINKED_DIRECTORY};
use crate::group::{PigeonGroupPolicy, PolicyError};
use crate::identity::{GroupJoinMaterial, LeafSupport, SigningPublicKey};

/// What makes a group being created one of persons.
pub(crate) struct FoundingPersons {
    pub(crate) directory: String,
    pub(crate) own_account: Option<[u8; 32]>,
    /// One for each person with an account or linked devices, this client's own included.
    pub(crate) lists: Vec<DeviceEvidence>,
}

impl FoundingPersons {
    pub(super) fn support(&self) -> LeafSupport {
        if self.directory == LINKED_DIRECTORY {
            LeafSupport::Linked(self.own_account)
        } else {
            LeafSupport::Persons(self.own_account)
        }
    }
}

/// Checks one member's join material the way a batch addition does: it is
/// bound to this group and to `requester`, who asked for it, its KeyPackage is valid, and the
/// member is not in the group yet.
pub(crate) fn admit_member(
    policy: &PigeonGroupPolicy,
    requester: SigningPublicKey,
    material: &GroupJoinMaterial,
) -> Result<KeyPackage, Error> {
    material.verify_for_requester(
        requester,
        policy.founder(),
        policy.group_id(),
        policy.coordination_id(),
    )?;
    if policy.members().contains(&material.member_identity()) {
        return Err(Error::GroupPolicy(PolicyError::InvalidRoster));
    }
    material.key_package().validated_key_package()
}

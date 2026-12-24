// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Commits that change who, or which devices, are in a version 5 or 6 group.

use openmls::prelude::KeyPackage;

use super::GroupEngine;
use super::admit_member;
use crate::Error;
use crate::directory::DeviceEvidence;
use crate::group::{ChainPlace, GroupAction, PendingMutation};
use crate::identity::{GroupJoinMaterial, GroupMemberKeys, SecureIdentity, SigningPublicKey};
use crate::storage::TransactionalOpenMlsStorage;

/// Join material, and the member who asked for it.
pub(crate) struct AdmittedMaterial {
    pub(crate) requester: SigningPublicKey,
    pub(crate) material: GroupJoinMaterial,
}

impl GroupEngine {
    /// Like [`Self::stage_add_members`] for a version 5 or 6 group: `evidence`
    /// says whose the devices are.
    pub(crate) fn stage_add_persons<I: SecureIdentity>(
        &mut self,
        identity: &I,
        storage: &mut TransactionalOpenMlsStorage,
        materials: Vec<AdmittedMaterial>,
        evidence: Vec<DeviceEvidence>,
        place: Option<ChainPlace>,
    ) -> Result<PendingMutation, Error> {
        let actor = identity.ensure_public_key(crate::IdentityPurpose::Root)?;
        let (member_keys, key_packages) = self.admit(materials)?;
        let action = GroupAction::AddPersons {
            actor,
            member_keys,
            evidence,
        };
        self.stage_commit(identity, storage, action, key_packages, None, place)
    }

    /// Stages one commit that makes a person's leaves follow `evidence`.
    pub(crate) fn stage_sync_devices<I: SecureIdentity>(
        &mut self,
        identity: &I,
        storage: &mut TransactionalOpenMlsStorage,
        evidence: DeviceEvidence,
        materials: Vec<AdmittedMaterial>,
        place: Option<ChainPlace>,
    ) -> Result<PendingMutation, Error> {
        if let Some(persons) = self.policy.persons() {
            persons.check_trust(&evidence)?;
        }
        let actor = identity.ensure_public_key(crate::IdentityPurpose::Root)?;
        let (member_keys, key_packages) = self.admit(materials)?;
        let action = GroupAction::SyncDevices {
            actor,
            evidence,
            member_keys,
        };
        self.stage_commit(identity, storage, action, key_packages, None, place)
    }

    /// Stages one commit that removes every admin device, by `evidence`, and moves
    /// the group to the relay mailbox `coordination_id`.
    pub(crate) fn stage_drop_lost_admins<I: SecureIdentity>(
        &mut self,
        identity: &I,
        storage: &mut TransactionalOpenMlsStorage,
        evidence: Vec<DeviceEvidence>,
        coordination_id: [u8; 32],
    ) -> Result<PendingMutation, Error> {
        if let Some(persons) = self.policy.persons() {
            for evidence in &evidence {
                persons.check_trust(evidence)?;
            }
        }
        let action = GroupAction::DropLostAdmins {
            actor: identity.ensure_public_key(crate::IdentityPurpose::Root)?,
            evidence,
            coordination_id,
        };
        self.stage_commit(identity, storage, action, Vec::new(), None, None)
    }

    fn admit(
        &self,
        materials: Vec<AdmittedMaterial>,
    ) -> Result<(Vec<GroupMemberKeys>, Vec<KeyPackage>), Error> {
        materials
            .into_iter()
            .map(|admitted| {
                let material = admitted.material;
                let key_package = admit_member(&self.policy, admitted.requester, &material)?;
                Ok((material.member_keys(), key_package))
            })
            .collect()
    }
}

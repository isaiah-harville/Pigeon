// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! The next step this device can take for one person: commit what is ready,
//! ask a missing device for its KeyPackage, or ask the admins.

use super::{DeviceWork, entry, position};
use crate::Error;
use crate::client::transaction::PigeonClient;
use crate::client::transaction::checkpoint::{find_stored_group, open_mls, stored_chain};
use crate::client::transaction::group_invitation::is_group_free;
use crate::client::transaction::group_policy::StagedAddition;
use crate::client::transaction::group_welcome::keeps_welcome_for;
use crate::client::transaction::persons::{chat_identity, may_open_chat};
use crate::client::{AppEvent, ClientOutput};
use crate::directory::{DeviceEvidence, MAX_REMEMBERED_DEVICES, PersonId};
use crate::group::{
    AdmittedMaterial, ChangeEvidence, DeviceRejection, GroupAction, GroupEngine, PigeonGroupPolicy,
    admit_member,
};
use crate::identity::{
    GroupJoinMaterial, IdentityPurpose, LeafSupport, MemberId, SecureIdentity, SigningPublicKey,
};
use crate::storage::{MlsScope, StateStore};
use crate::wire::{PROTOCOL_VERSION, proto};

pub(super) struct Step<'a> {
    pub(super) command_id: &'a str,
    pub(super) stored: proto::StoredGroup,
    pub(super) policy: PigeonGroupPolicy,
    pub(super) id: PersonId,
    pub(super) person: Vec<u8>,
    pub(super) work: DeviceWork,
    pub(super) now_ms: i64,
    pub(super) own_relay_urls: &'a [String],
}

impl<S: StateStore, I: SecureIdentity> PigeonClient<S, I> {
    /// Takes the next steps for one person's devices, and returns whether there
    /// was any. Removing a device never waits for adding one.
    pub(in crate::client::transaction) fn stage_sync_group_devices(
        &self,
        command_id: &str,
        sync: &proto::SyncGroupDevices,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
    ) -> Result<bool, Error> {
        let stored = find_stored_group(candidate, &sync.group_id)?;
        let policy = PigeonGroupPolicy::decode(&stored.policy)?;
        let local = self.identity.ensure_public_key(IdentityPurpose::Root)?;
        let id = PersonId::from_bytes(&sync.person_id)?;
        let id = self.person_meant(candidate, &policy, id)?;
        if !self.can_change_devices(candidate, &stored, &policy, local) {
            return Ok(false);
        }
        let before = candidate.clone();
        let step = Step {
            command_id,
            work: self.device_work(candidate, &policy, &id)?,
            stored,
            policy,
            id,
            person: id.to_bytes(),
            now_ms: sync.now_ms,
            own_relay_urls: &sync.own_relay_urls,
        };
        self.stage_introduce(&step, candidate, output)?;
        let commits = step.policy.commits_requests(local);
        if step.work.is_done() && !(commits && self.has_rejection(candidate, &step)) {
            candidate.pending_group_devices.retain(|pending| {
                pending.group_id != sync.group_id || pending.person_id != step.person
            });
            return Ok(*candidate != before);
        }
        if let Some(evidence) = self.lost_admin_evidence(candidate, &step.policy)? {
            self.stage_drop_lost_admins(&step, evidence, candidate, output)?;
            return Ok(*candidate != before);
        }
        self.stage_tell_no_room(&step, candidate, output);
        self.stage_ask_devices(&step, candidate, output)?;
        let is_dropped = step.work.dropped.contains(&MemberId::of(&local));
        let stays = self.person_in(candidate, &step.id)?.is_none_or(|person| {
            let local = MemberId::of(&local);
            person.effective_devices().contains(&local)
                || step
                    .policy
                    .persons()
                    .is_some_and(|persons| persons.person_of(&local) != Some(step.id))
        });
        if commits && stays && !is_dropped {
            self.stage_commit_devices(&step, local, candidate, output)?;
        } else {
            self.stage_ask_admins(&step, candidate, output)?;
        }
        Ok(*candidate != before || !output.outbound.is_empty() || !output.events.is_empty())
    }

    /// Whether this device may change who is in the group at all now. One that is
    /// leaving does so only while no admin's device can.
    pub(super) fn can_change_devices(
        &self,
        state: &proto::ClientCheckpoint,
        stored: &proto::StoredGroup,
        policy: &PigeonGroupPolicy,
        local: SigningPublicKey,
    ) -> bool {
        policy.persons().is_some()
            && !policy.dissolved()
            && policy.members().contains(&local)
            && stored.held_commit.is_none()
            && (!state
                .pending_group_leaves
                .iter()
                .any(|leave| leave.group_id == stored.group_id)
                || policy.lacks_admins()
                || matches!(self.lost_admin_evidence(state, policy), Ok(Some(_))))
    }

    /// Whether a sync would find something this device can do.
    pub(super) fn has_step(
        &self,
        state: &proto::ClientCheckpoint,
        policy: &PigeonGroupPolicy,
        id: &PersonId,
        work: &DeviceWork,
        local: SigningPublicKey,
    ) -> bool {
        let pending = position(state, policy.group_id().as_bytes(), &id.to_bytes())
            .map(|at| &state.pending_group_devices[at]);
        let is_told = |device: &MemberId| {
            pending.is_some_and(|pending| {
                let is_it = |told: &Vec<u8>| told.as_slice() == device.as_bytes();
                pending.told_not_added.iter().any(is_it)
            })
        };
        let has_room = policy.members().len() < policy.max_leaves();
        work.is_urgent()
            || pending.is_some_and(|pending| pending.is_introduction_due)
            || !work.rejected.is_empty()
            || work.missing.iter().any(|device| {
                if has_room {
                    chat_identity(state, device).is_some()
                        || may_open_chat(state, id, device).unwrap_or_default()
                        || pending.is_some_and(|pending| !pending.materials.is_empty())
                } else {
                    !is_told(device)
                }
            })
            || policy.commits_requests(local)
                && pending.is_some_and(|pending| !pending.rejections.is_empty())
    }

    fn has_rejection(&self, state: &proto::ClientCheckpoint, step: &Step) -> bool {
        position(state, &step.stored.group_id, &step.person)
            .is_some_and(|at| !state.pending_group_devices[at].rejections.is_empty())
    }

    fn stage_tell_no_room(
        &self,
        step: &Step,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
    ) {
        if step.work.is_urgent() || step.policy.members().len() < step.policy.max_leaves() {
            return;
        }
        let pending = entry(candidate, &step.stored.group_id, &step.person);
        for device in &step.work.missing {
            let member_id = device.as_bytes().to_vec();
            if pending.told_not_added.contains(&member_id) {
                continue;
            }
            if pending.told_not_added.len() >= MAX_REMEMBERED_DEVICES {
                pending.told_not_added.remove(0);
            }
            pending.told_not_added.push(member_id.clone());
            output.events.push(AppEvent {
                inner: proto::AppEvent {
                    version: PROTOCOL_VERSION,
                    event_id: format!("{}:no-room:{}", step.command_id, output.events.len()),
                    body: Some(proto::app_event::Body::GroupDeviceNotAdded(
                        proto::GroupDeviceNotAdded {
                            group_id: step.stored.group_id.clone(),
                            person_id: step.person.clone(),
                            member_id,
                        },
                    )),
                },
            });
        }
    }

    /// Commits a rejection or else what the list changes
    /// and the join material at hand allows.
    fn stage_commit_devices(
        &self,
        step: &Step,
        local: SigningPublicKey,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
    ) -> Result<(), Error> {
        if !is_group_free(candidate, &step.stored.group_id) {
            return Ok(());
        }
        if let Some(rejection) = self.next_rejection(step, candidate)? {
            return self.stage_commit_rejection(step, local, rejection, candidate, output);
        }
        let materials = if keeps_welcome_for(candidate, &step.stored.group_id) {
            Vec::new()
        } else {
            self.usable_materials(step, candidate)
        };
        let Some((evidence, materials)) = self.next_evidence(step, materials, candidate)? else {
            return Ok(());
        };
        if materials.is_empty() && !step.work.is_urgent() {
            return Ok(());
        }
        let adds = !materials.is_empty();
        let staged = match self.build_device_sync(step, &evidence, materials, candidate) {
            Err(error) if adds && !error.may_clear() => {
                entry(candidate, &step.stored.group_id, &step.person)
                    .materials
                    .clear();
                if !step.work.is_urgent() {
                    return Ok(());
                }
                self.build_device_sync(step, &evidence, Vec::new(), candidate)?
            }
            staged => staged?,
        };
        self.stage_group_addition(step.command_id, &step.stored, staged, candidate, output)
    }

    /// What to show the group next about the person, and the devices it lets in.
    pub(super) fn next_evidence(
        &self,
        step: &Step,
        materials: Vec<AdmittedMaterial>,
        state: &proto::ClientCheckpoint,
    ) -> Result<Option<(DeviceEvidence, Vec<AdmittedMaterial>)>, Error> {
        let is_linked = |policy: &PigeonGroupPolicy| {
            let persons = policy.persons();
            persons.is_some_and(|persons| persons.are_linked())
        };
        if is_linked(&step.policy) {
            return self.next_statement(step, materials, state);
        }
        let list = self.vouched_list(state, &step.id)?;
        Ok(list.map(|list| (DeviceEvidence::Listed(list), materials)))
    }

    fn build_device_sync(
        &self,
        step: &Step,
        evidence: &DeviceEvidence,
        materials: Vec<AdmittedMaterial>,
        candidate: &proto::ClientCheckpoint,
    ) -> Result<StagedAddition, Error> {
        let destinations = materials
            .iter()
            .map(|admitted| admitted.material.member_identity().to_vec())
            .collect();
        let package_hashes = materials
            .iter()
            .map(|admitted| admitted.material.package_hash())
            .collect();
        let mut mls_storage = open_mls(candidate, MlsScope::group(&step.stored.group_id))?;
        let mut engine =
            GroupEngine::restore(&mls_storage, step.policy.clone(), step.stored.epoch)?;
        let read = stored_chain(&step.stored, &step.policy)?.place();
        let pending = engine.stage_sync_devices(
            &self.identity,
            &mut mls_storage,
            evidence.clone(),
            materials,
            read,
        )?;
        Ok(StagedAddition {
            mls_storage,
            pending,
            destinations,
            package_hashes,
            evidence: ChangeEvidence::of_devices(vec![evidence.clone()]),
        })
    }

    /// The join material of missing devices that still passes every check, as
    /// many as fit the group.
    pub(super) fn usable_materials(
        &self,
        step: &Step,
        candidate: &proto::ClientCheckpoint,
    ) -> Vec<AdmittedMaterial> {
        let room = step
            .policy
            .max_leaves()
            .saturating_sub(step.policy.members().len());
        let Some(at) = position(candidate, &step.stored.group_id, &step.person) else {
            return Vec::new();
        };
        candidate.pending_group_devices[at]
            .materials
            .iter()
            .filter_map(|stored| {
                let requester = SigningPublicKey::from_bytes(&stored.requester_identity).ok()?;
                let material = GroupJoinMaterial::decode(&stored.join_material).ok()?;
                let is_theirs = is_device_of(&material, &step.id)
                    && step
                        .work
                        .missing
                        .contains(&MemberId::of(&material.member_identity()));
                admit_member(&step.policy, requester, &material)
                    .ok()
                    .filter(|_| is_theirs)?;
                Some(AdmittedMaterial {
                    requester,
                    material,
                })
            })
            .take(room)
            .collect()
    }

    /// A rejection to commit: this device's own, or one a member sent.
    fn next_rejection(
        &self,
        step: &Step,
        candidate: &mut proto::ClientCheckpoint,
    ) -> Result<Option<DeviceRejection>, Error> {
        if let Some(device) = step.work.rejected.first() {
            return DeviceRejection::sign(&self.identity, step.policy.group_id(), *device).map(Some);
        }
        let Some(at) = position(candidate, &step.stored.group_id, &step.person) else {
            return Ok(None);
        };
        let rejections = &mut candidate.pending_group_devices[at].rejections;
        rejections.retain(|rejection| {
            DeviceRejection::from_proto(rejection)
                .is_ok_and(|rejection| rejection.is_allowed(&step.policy))
        });
        rejections
            .first()
            .map(DeviceRejection::from_proto)
            .transpose()
    }

    fn stage_commit_rejection(
        &self,
        step: &Step,
        local: SigningPublicKey,
        rejection: DeviceRejection,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
    ) -> Result<(), Error> {
        let (actor, device) = rejection.verify(&step.policy)?;
        let mut mls_storage = open_mls(candidate, MlsScope::group(&step.stored.group_id))?;
        let mut engine =
            GroupEngine::restore(&mls_storage, step.policy.clone(), step.stored.epoch)?;
        let action = GroupAction::RejectDevice {
            actor,
            committer: local,
            device: Box::new(device),
        };
        let pending = engine.stage_candidate(&self.identity, &mut mls_storage, action)?;
        let staged = StagedAddition {
            mls_storage,
            pending,
            destinations: Vec::new(),
            package_hashes: Vec::new(),
            evidence: ChangeEvidence::of_rejection(rejection),
        };
        self.stage_group_addition(step.command_id, &step.stored, staged, candidate, output)
    }
}

pub(super) fn is_device_of(material: &GroupJoinMaterial, id: &PersonId) -> bool {
    material.support().is_ok_and(|support| {
        support != LeafSupport::Devices && support.person().map(PersonId::Account) == Some(*id)
    })
}

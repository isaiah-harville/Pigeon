// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! What members send each other to change a person's devices, and the join
//! material this device asked for. Nothing here is taken on a member's word:
//! a list is the directory's, a statement or rejection is signed by a device
//! of the person, and join material by the device it adds.

use super::speaking::{keep_spoken, mark_shown};
use super::sync::is_device_of;
use super::{entry, position};
use crate::Error;
use crate::client::transaction::PigeonClient;
use crate::client::transaction::persons::chat_identity;
use crate::client::{ClientOutput, OutboundItem};
use crate::directory::{DeviceEvidence, MAX_REMEMBERED_DEVICES, PersonId};
use crate::group::{DeviceRejection, PigeonGroupPolicy, admit_member};
use crate::identity::{
    GroupJoinMaterial, IdentityPurpose, MemberId, SecureIdentity, SigningPublicKey,
};
use crate::storage::StateStore;
use crate::wire::proto;

impl<S: StateStore, I: SecureIdentity> PigeonClient<S, I> {
    /// Keeps what a member asks of this admin's device, for the next sync of
    /// that person. A request that would change nothing leaves nothing.
    pub(in crate::client::transaction) fn stage_apply_device_request(
        &self,
        command_id: &str,
        policy: &PigeonGroupPolicy,
        sender: SigningPublicKey,
        request: &proto::GroupDeviceRequest,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
    ) -> Result<(), Error> {
        let local = self.identity.ensure_public_key(IdentityPurpose::Root)?;
        let Some(persons) = policy.persons() else {
            return Ok(());
        };
        let commits = policy.commits_requests(local);
        if let Some(evidence) = &request.list
            && persons.are_linked()
        {
            let evidence = DeviceEvidence::read_linked(evidence)?;
            let Some(said) = evidence.as_said() else {
                return Err(Error::MalformedBundle);
            };
            mark_shown(candidate, policy, said);
            if !commits || !persons.has_person_in(&evidence) {
                return Ok(());
            }
            keep_spoken(candidate, policy, said.clone())?;
            let id = evidence.person_id();
            return self.keep_request_material(policy, &id, sender, request, candidate);
        }
        if !commits {
            return Ok(());
        }
        if let Some(rejection) = &request.rejection {
            return keep_rejection(policy, rejection, candidate);
        }
        let list = request.list.as_ref().ok_or(Error::MalformedBundle)?;
        let evidence = DeviceEvidence::read_list(self.directory.as_ref(), list)?;
        let list = evidence.as_list().ok_or(Error::MalformedBundle)?;
        if !list.is_trusted() || !persons.has_person_in(&evidence) {
            return Ok(());
        }
        self.stage_take_group_list(
            &format!("{command_id}:request-list"),
            list.held().clone(),
            candidate,
            output,
        )?;
        self.keep_request_material(policy, &evidence.person_id(), sender, request, candidate)
    }

    fn keep_request_material(
        &self,
        policy: &PigeonGroupPolicy,
        id: &PersonId,
        sender: SigningPublicKey,
        request: &proto::GroupDeviceRequest,
        candidate: &mut proto::ClientCheckpoint,
    ) -> Result<(), Error> {
        if !request.join_material.is_empty() {
            let material = GroupJoinMaterial::decode(&request.join_material)?;
            self.keep_material(policy, id, sender, &material, candidate)?;
        }
        Ok(())
    }

    /// Takes the material of a device this client asked for, and goes on with
    /// that device at once. Returns whether it had asked.
    pub(in crate::client::transaction) fn stage_apply_device_material(
        &self,
        command_id: &str,
        policy: &PigeonGroupPolicy,
        material: &GroupJoinMaterial,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
    ) -> Result<bool, Error> {
        let device = MemberId::of(&material.member_identity());
        let asked = candidate
            .pending_group_devices
            .iter()
            .filter(|pending| pending.group_id == policy.group_id().as_bytes())
            .find(|pending| {
                let mut asked = pending.asked.iter();
                asked.any(|asked| asked.member_id.as_slice() == device.as_bytes())
            })
            .map(|pending| {
                let asked = pending.asked.iter().map(|asked| asked.at_ms);
                let sent = pending.sent.iter().map(|sent| sent.at_ms);
                let last_known_ms = asked.chain(sent).max().unwrap_or_default();
                (pending.person_id.clone(), last_known_ms)
            });
        let Some((person_id, now_ms)) = asked else {
            return Ok(false);
        };
        if material.coordination_id() != policy.coordination_id() {
            return Ok(true);
        }
        let id = PersonId::from_bytes(&person_id)?;
        let local = self.identity.ensure_public_key(IdentityPurpose::Root)?;
        self.keep_material(policy, &id, local, material, candidate)?;
        let sync = proto::SyncGroupDevices {
            group_id: policy.group_id().as_bytes().to_vec(),
            person_id,
            now_ms,
            own_relay_urls: Vec::new(),
        };
        self.stage_sync_group_devices(&format!("{command_id}:device"), &sync, candidate, output)?;
        Ok(true)
    }

    /// Keeps the material of a device the person is missing, for the next sync.
    /// Returns false for one that is not theirs now, or that was rejected.
    pub(in crate::client::transaction) fn keep_material(
        &self,
        policy: &PigeonGroupPolicy,
        id: &PersonId,
        requester: SigningPublicKey,
        material: &GroupJoinMaterial,
        candidate: &mut proto::ClientCheckpoint,
    ) -> Result<bool, Error> {
        let member = material.member_identity();
        if let Some(said) = material.linked_devices()?
            && said.word().person_id() == *id
        {
            keep_spoken(candidate, policy, said)?;
        }
        let is_consumed = candidate
            .consumed_key_package_hashes
            .iter()
            .any(|hash| hash.as_slice() == material.package_hash());
        let is_missing = self
            .device_work(candidate, policy, id)?
            .missing
            .contains(&MemberId::of(&member));
        if is_consumed || !is_missing || !is_device_of(material, id) {
            return Ok(policy.members().contains(&member));
        }
        admit_member(policy, requester, material)?;
        let pending = entry(candidate, policy.group_id().as_bytes(), &id.to_bytes());
        pending.materials.retain(|known| {
            GroupJoinMaterial::decode(&known.join_material)
                .is_ok_and(|known| known.member_identity() != member)
        });
        if pending.materials.len() < MAX_REMEMBERED_DEVICES {
            pending.materials.push(proto::GroupDeviceMaterial {
                requester_identity: requester.to_vec(),
                join_material: material.encode(),
            });
        }
        Ok(true)
    }

    /// Passes a Welcome's notice on to the device it is for, if this client asked
    /// for that device or is another one of the same person. So a member who asks
    /// and then says nothing cannot keep the device out.
    pub(in crate::client::transaction) fn stage_pass_on_welcome(
        &self,
        command_id: &str,
        policy: &PigeonGroupPolicy,
        sender: SigningPublicKey,
        welcome: &proto::GroupDeviceWelcome,
        candidate: &proto::ClientCheckpoint,
        output: &mut ClientOutput,
    ) -> Result<(), Error> {
        let local = self.identity.ensure_public_key(IdentityPurpose::Root)?;
        let device = SigningPublicKey::from_bytes(&welcome.member_identity)?;
        let person = policy.person_of(device);
        let is_for_this = welcome.recipient_identity == local.as_slice()
            || person.is_some() && person == policy.person_of(local);
        let has_chat = chat_identity(candidate, &MemberId::of(&device)).is_some();
        if !is_for_this
            || !has_chat
            || device == local
            || !policy.may_have_added(MemberId::of(&sender), device)
            || !policy.members().contains(&device)
        {
            return Ok(());
        }
        output.outbound.push(OutboundItem {
            inner: proto::OutboundItem {
                item_id: format!("{command_id}:pass-on"),
                kind: proto::OutboundKind::GroupWelcome as i32,
                relay_url: policy.relay_url().to_owned(),
                destination: welcome.member_identity.clone(),
                payload: welcome.notice.clone(),
                ..Default::default()
            },
        });
        Ok(())
    }
}

fn keep_rejection(
    policy: &PigeonGroupPolicy,
    encoded: &proto::GroupDeviceRejection,
    candidate: &mut proto::ClientCheckpoint,
) -> Result<(), Error> {
    let rejection = DeviceRejection::from_proto(encoded)?;
    if !rejection.is_allowed(policy) {
        return Ok(());
    }
    let (_, device) = rejection.verify(policy)?;
    let Some(id) = policy.person_of(device) else {
        return Ok(());
    };
    let person = id.to_bytes();
    let is_known = position(candidate, policy.group_id().as_bytes(), &person).is_some_and(|at| {
        candidate.pending_group_devices[at]
            .rejections
            .iter()
            .any(|known| known.member_id == encoded.member_id)
    });
    let pending = entry(candidate, policy.group_id().as_bytes(), &person);
    if !is_known && pending.rejections.len() < MAX_REMEMBERED_DEVICES {
        pending.rejections.push(encoded.clone());
    }
    Ok(())
}

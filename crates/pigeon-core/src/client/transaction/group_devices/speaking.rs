// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! What this client can show a version 6 group of a person's linked devices: its
//! own word about its own person, and what others' devices signed.

use std::collections::BTreeSet;

use super::sync::Step;
use super::{DeviceWork, entry, position};
use crate::Error;
use crate::client::ClientOutput;
use crate::client::transaction::PigeonClient;
use crate::client::transaction::persons::{linked_person_with, own_account, own_links};
use crate::directory::{
    DeviceEvidence, DirectoryError, LinkedDevices, PersonId, SpokenDevices, Word,
    remember_spoken_in_group,
};
use crate::group::{
    AdmittedMaterial, GroupApplication, GroupPersons, LinkedChange, PigeonGroupPolicy, PolicyError,
};
use crate::identity::{GroupJoinMaterial, LeafSupport, MemberId, SecureIdentity};
use crate::storage::StateStore;
use crate::wire::proto;

pub(super) enum Statement {
    /// This device can sign it when it is needed.
    Own(Box<LinkedDevices>, MemberId),
    Held(Box<SpokenDevices>),
}

impl Statement {
    fn held(said: SpokenDevices) -> Self {
        Self::Held(Box::new(said))
    }

    fn word(&self) -> Word {
        match self {
            Self::Own(linked, local) => linked.word_of(*local),
            Self::Held(said) => said.word(),
        }
    }
}

impl<S: StateStore, I: SecureIdentity> PigeonClient<S, I> {
    /// The linked person whom `id` in the group stands for. One device there may be
    /// linked to others that the group does not know yet.
    pub(super) fn person_meant(
        &self,
        state: &proto::ClientCheckpoint,
        policy: &PigeonGroupPolicy,
        id: PersonId,
    ) -> Result<PersonId, Error> {
        let PersonId::Device(device) = id else {
            return Ok(id);
        };
        if !policy.persons().is_some_and(|persons| persons.are_linked()) {
            return Ok(id);
        }
        if let Some(linked) = linked_person_with(state, &device)? {
            return Ok(linked);
        }
        let as_first = PersonId::of_linked(&device);
        let group_id = policy.group_id();
        let of_group = state
            .pending_group_devices
            .iter()
            .filter(|pending| pending.group_id == group_id.as_bytes());
        for pending in of_group {
            let is_theirs = pending.person_id == as_first.to_bytes()
                || spoken_in(pending)?
                    .iter()
                    .any(|said| said.word().by == device);
            if is_theirs {
                return PersonId::from_bytes(&pending.person_id);
            }
        }
        Ok(id)
    }

    /// Every statement about the person that this client can show, its own first:
    /// it holds what the others say.
    pub(super) fn statements(
        &self,
        state: &proto::ClientCheckpoint,
        group_id: &[u8],
        id: &PersonId,
    ) -> Result<Vec<Statement>, Error> {
        let local = self.member_id()?;
        let own = own_links(state)?.filter(|own| {
            own.account().person_id() == *id && own.current().contains(&local) && self.reads_links
        });
        let mut statements: Vec<_> = own
            .into_iter()
            .map(|own| Statement::Own(Box::new(own), local))
            .collect();
        if let Some(person) = self.person_in(state, id)? {
            statements.extend(person.spoken().iter().cloned().map(Statement::held));
        }
        if let Some(at) = position(state, group_id, &id.to_bytes()) {
            let spoken = spoken_in(&state.pending_group_devices[at])?;
            statements.extend(spoken.into_iter().map(Statement::held));
        }
        Ok(statements)
    }

    pub(super) fn show(&self, statement: &Statement) -> Result<DeviceEvidence, Error> {
        let said = match statement {
            Statement::Own(linked, _) => self.speak(linked)?,
            Statement::Held(said) => SpokenDevices::clone(said),
        };
        Ok(DeviceEvidence::Linked(Box::new(said)))
    }

    pub(super) fn linked_work(
        &self,
        state: &proto::ClientCheckpoint,
        policy: &PigeonGroupPolicy,
        id: &PersonId,
    ) -> Result<DeviceWork, Error> {
        let Some(persons) = policy.persons() else {
            return Ok(DeviceWork::default());
        };
        let statements = self.statements(state, policy.group_id().as_bytes(), id)?;
        let words: Vec<_> = statements.iter().map(Statement::word).collect();
        let mut change = persons.change_by(id, &words);
        if let Some(known) = self.person_in(state, id)?
            && let Some(linked) = known.linked()
        {
            change.missing.retain(|device| !linked.is_removed(device));
        }
        Ok(DeviceWork {
            dropped: change.dropped,
            missing: change.missing,
            rejected: Vec::new(),
            is_behind: change.is_behind,
        })
    }

    /// The first statement that lets the group take something: a removal, a device
    /// that is here on its own, or one of `materials`. Returns those it lets in.
    pub(super) fn next_statement(
        &self,
        step: &Step,
        materials: Vec<AdmittedMaterial>,
        state: &proto::ClientCheckpoint,
    ) -> Result<Option<(DeviceEvidence, Vec<AdmittedMaterial>)>, Error> {
        let Some(persons) = step.policy.persons() else {
            return Ok(None);
        };
        for statement in self.statements(state, &step.stored.group_id, &step.id)? {
            let change = persons.change_by(&step.id, &[statement.word()]);
            let is_let_in = |admitted: &AdmittedMaterial| {
                let device = MemberId::of(&admitted.material.member_identity());
                change.missing.contains(&device)
            };
            if change.is_behind || !change.dropped.is_empty() || materials.iter().any(is_let_in) {
                let (let_in, _) = materials.into_iter().partition(is_let_in);
                return Ok(Some((self.show(&statement)?, let_in)));
            }
        }
        Ok(None)
    }

    /// One statement for each person who is an admin, if they take every admin
    /// device out of the group.
    pub(super) fn lost_admin_statements(
        &self,
        state: &proto::ClientCheckpoint,
        policy: &PigeonGroupPolicy,
    ) -> Result<Option<Vec<DeviceEvidence>>, Error> {
        let Some(persons) = policy.persons() else {
            return Ok(None);
        };
        let mut evidence = Vec::new();
        let mut meant = BTreeSet::new();
        for admin in policy.admin_persons() {
            let id = self.person_meant(state, policy, admin)?;
            if !meant.insert(id) {
                continue;
            }
            let statements = self.statements(state, policy.group_id().as_bytes(), &id)?;
            let is_enough = |statement: &&Statement| {
                let change = persons.change_by(&id, &[statement.word()]);
                let devices = persons.get(&admin).map(|person| person.devices());
                devices.is_some_and(|devices| {
                    devices.iter().all(|device| change.dropped.contains(device))
                })
            };
            let Some(statement) = statements.iter().find(is_enough) else {
                return Ok(None);
            };
            evidence.push(self.show(statement)?);
        }
        Ok(policy.loses_admins_to(&evidence).then_some(evidence))
    }

    /// Who is linked to the devices that `materials` add to a version 6 group, as one
    /// of their own devices says. That has to name each one here that says it is theirs,
    /// and nobody else here. A device that this client knows was removed is
    /// refused, whatever it says itself.
    pub(super) fn linked_evidence_for(
        &self,
        state: &proto::ClientCheckpoint,
        materials: &[GroupJoinMaterial],
    ) -> Result<Vec<DeviceEvidence>, Error> {
        let mut devices_of = std::collections::BTreeMap::<_, BTreeSet<_>>::new();
        for material in materials {
            let LeafSupport::Linked(claimed) = material.support()? else {
                return Err(PolicyError::MemberCannotFollow.into());
            };
            if let Some(claimed) = claimed {
                let device = MemberId::of(&material.member_identity());
                let devices = devices_of.entry(PersonId::Account(claimed)).or_default();
                devices.insert(device);
            }
        }
        let (local, own) = (self.member_id()?, own_account(state)?);
        let mut here: BTreeSet<_> = materials
            .iter()
            .map(|material| MemberId::of(&material.member_identity()))
            .collect();
        here.insert(local);
        let mut evidence = Vec::new();
        for (id, devices) in devices_of {
            let mut statements = Vec::new();
            for material in materials {
                let said = material.linked_devices()?;
                let is_theirs = |said: &SpokenDevices| said.word().person_id() == id;
                statements.extend(said.filter(is_theirs).map(Statement::held));
            }
            statements.extend(self.statements(state, &[], &id)?);
            let is_removed = |device: &MemberId| {
                let words = statements.iter().map(Statement::word);
                words
                    .into_iter()
                    .any(|word| word.devices.is_removed(device))
            };
            let known = self.person_in(state, &id)?;
            let linked = known.as_ref().and_then(|person| person.linked());
            if devices.iter().any(|device| {
                is_removed(device) || linked.is_some_and(|linked| linked.is_removed(device))
            }) {
                return Err(crate::directory::LinkError::WasRemoved.into());
            }
            let mut theirs = devices;
            if own.as_ref().is_some_and(|own| own.person_id() == id) {
                theirs.insert(local);
            }
            let names_only_theirs = |statement: &&Statement| {
                let current = statement.word().devices.current();
                here.iter()
                    .filter(|device| current.contains(device))
                    .eq(&theirs)
            };
            let statement = statements.iter().find(names_only_theirs);
            evidence.push(self.show(statement.ok_or(DirectoryError::NoList)?)?);
        }
        Ok(evidence)
    }

    /// Shows the group its own person's devices, if that is due. People who joined
    /// have only an admin's word for them.
    pub(super) fn stage_introduce(
        &self,
        step: &Step,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
    ) -> Result<(), Error> {
        let Some(at) = position(candidate, &step.stored.group_id, &step.person) else {
            return Ok(());
        };
        if !std::mem::take(&mut candidate.pending_group_devices[at].is_introduction_due) {
            return Ok(());
        }
        let local = self.member_id()?;
        let Some(own) = own_links(candidate)?.filter(|own| own.current().contains(&local)) else {
            return Ok(());
        };
        let said = DeviceEvidence::Linked(Box::new(self.speak(&own)?));
        self.queue_group_application(
            &format!("{}:introduction", step.command_id),
            &step.stored.group_id,
            GroupApplication::DeviceRequest(proto::GroupDeviceRequest {
                list: Some(said.to_proto()),
                ..Default::default()
            }),
            proto::OutboundDelivery::Quiet,
            candidate,
            output,
        )?;
        Ok(())
    }
}

/// Makes the introduction of `local`'s person due after `added` joined, if the
/// person is linked and this is the device that speaks for them.
pub(in crate::client::transaction) fn plan_introduction(
    candidate: &mut proto::ClientCheckpoint,
    policy: &PigeonGroupPolicy,
    local: &MemberId,
    added: &[MemberId],
) {
    let Some(persons) = policy.persons().filter(|persons| persons.are_linked()) else {
        return;
    };
    let Some(id @ PersonId::Account(_)) = persons.person_of(local) else {
        return;
    };
    let speaks = persons
        .get(&id)
        .is_some_and(|person| person.devices().first() == Some(local));
    let is_someone_else = |device: &MemberId| persons.person_of(device) != Some(id);
    if speaks && added.iter().any(is_someone_else) {
        let group_id = policy.group_id();
        entry(candidate, group_id.as_bytes(), &id.to_bytes()).is_introduction_due = true;
    }
}

pub(in crate::client::transaction) fn still_members(
    ids: &[Vec<u8>],
    policy: &PigeonGroupPolicy,
) -> Vec<Vec<u8>> {
    let members: BTreeSet<_> = policy.members().iter().map(MemberId::of).collect();
    let is_member = |id: &&Vec<u8>| {
        members
            .iter()
            .any(|member| member.as_bytes() == id.as_slice())
    };
    ids.iter().filter(is_member).cloned().collect()
}

pub(super) fn spoken_in(pending: &proto::PendingGroupDevices) -> Result<Vec<SpokenDevices>, Error> {
    let read =
        |encoded: &Vec<u8>| SpokenDevices::from_verified(encoded).map_err(|_| Error::Serialization);
    pending.spoken_devices.iter().map(read).collect()
}

/// Forgets the statements that would change nothing in the group any more.
pub(super) fn forget_followed(pending: &mut proto::PendingGroupDevices, persons: &GroupPersons) {
    pending.spoken_devices.retain(|encoded| {
        SpokenDevices::from_verified(encoded).is_ok_and(|said| {
            let word = said.word();
            persons.change_by(&word.person_id(), &[word]) != LinkedChange::default()
        })
    });
}

pub(super) fn keep_spoken(
    candidate: &mut proto::ClientCheckpoint,
    policy: &PigeonGroupPolicy,
    said: SpokenDevices,
) -> Result<(), Error> {
    let group_id = policy.group_id();
    let pending = entry(
        candidate,
        group_id.as_bytes(),
        &said.word().person_id().to_bytes(),
    );
    let mut spoken = spoken_in(pending)?;
    remember_spoken_in_group(&mut spoken, said, |id| policy.member_with_id(*id).is_some());
    pending.spoken_devices = spoken.iter().map(SpokenDevices::encode).collect();
    Ok(())
}

/// Remembers which devices of a person here showed that they are theirs.
pub(super) fn mark_shown(
    candidate: &mut proto::ClientCheckpoint,
    policy: &PigeonGroupPolicy,
    said: &SpokenDevices,
) {
    let word = said.word();
    let person = policy
        .persons()
        .and_then(|persons| persons.get(&word.person_id()));
    let stored = candidate
        .groups
        .iter_mut()
        .find(|stored| stored.group_id == policy.group_id().as_bytes());
    let (Some(person), Some(stored)) = (person, stored) else {
        return;
    };
    let current = word.devices.current();
    let shown = person.devices().intersection(&current);
    stored
        .shown_member_ids
        .extend(shown.map(|device| device.as_bytes().to_vec()));
    stored.shown_member_ids.sort_unstable();
    stored.shown_member_ids.dedup();
}

// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Linked devices in groups of devices (ADR 0023). A group of linked people keeps
//! their devices itself (ADR 0024). Here each is a member of its own. A device
//! of the user's that is an admin brings in the others and makes them admins,
//! once each, and every admin's app takes out devices that were removed. A
//! contact's new device is never added on its own: an admin decides that.

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use pigeon_core::{MemberId, Person, SigningPublicKey, wire_proto as proto};
use proto::GroupPolicyChangeKind as Kind;

use super::{HeldNote, key, member};
use crate::client::group_devices::{ADMIN_STEP, FIRST_RETRY, MAX_WAIT, Synced};
use crate::client::group_upgrade::is_upgraded;
use crate::client::{Client, ClientError, Contact, Group, now_ms};

/// The next change in one group, and when it is made.
pub(crate) struct Sync {
    at: Instant,
    retry: Duration,
    step: Step,
    needs_keys: bool,
}

/// What to do about a device, by member id.
#[derive(Clone, PartialEq, Eq)]
enum Step {
    Remove(String),
    Add(String),
    Promote(String),
}

impl Client {
    /// Takes the next step in each group whose time has come by `now`, and what
    /// else about linking waits for no event.
    pub(in crate::client) fn sync_linked_devices(
        &mut self,
        now: Instant,
        synced: &mut Synced,
    ) -> Result<(), ClientError> {
        synced.took_step |= self.catch_up_linking()?;
        if self.held_link_note == HeldNote::Ready {
            self.held_link_note = HeldNote::None;
            synced.took_step = true;
        }
        let left = self
            .link_deadline_ms()
            .and_then(|end| u64::try_from(end - now_ms()).ok());
        if let Some(left) = left.filter(|left| *left > 0) {
            synced.wake_by(now + Duration::from_millis(left));
        }
        let me = self.member_id();
        let own = self.own_linked()?;
        let own = own.filter(|own| own.effective_devices().contains(&me));
        if own.is_none() && self.directory.linking.groups.is_empty() {
            self.linked_syncs.clear();
            return Ok(());
        }
        let mut waiting = BTreeSet::new();
        for group in self.groups_of_devices()? {
            self.note_linked_leaves(&group, own.as_ref())?;
            let Some(step) = self.next_linked_step(&group, own.as_ref())? else {
                continue;
            };
            waiting.insert(group.group_id.clone());
            let known = self.linked_syncs.get(&group.group_id);
            if known.is_none_or(|sync| sync.step != step) {
                let sync = Sync {
                    at: now + self.linked_head_start(&group, &step),
                    retry: FIRST_RETRY,
                    step: step.clone(),
                    needs_keys: false,
                };
                self.linked_syncs.insert(group.group_id.clone(), sync);
            }
            let Some(sync) = self.linked_syncs.get_mut(&group.group_id) else {
                continue;
            };
            if sync.at > now {
                synced.wake_by(sync.at);
                continue;
            }
            sync.at = now + sync.retry;
            sync.retry = (sync.retry * 2).min(MAX_WAIT);
            synced.wake_by(sync.at);
            let done = self.take_linked_step(&group, step);
            let needs_keys = done.as_ref().is_err_and(ClientError::needs_keys);
            if let Some(sync) = self.linked_syncs.get_mut(&group.group_id) {
                sync.needs_keys = needs_keys;
            }
            match done {
                Ok(()) => synced.took_step = true,
                Err(error) if !needs_keys => {
                    synced.failed.get_or_insert(error);
                }
                Err(_) => {}
            }
        }
        self.linked_syncs.retain(|id, _| waiting.contains(id));
        Ok(())
    }

    fn groups_of_devices(&self) -> Result<Vec<Group>, ClientError> {
        let mut groups = self.open_groups()?;
        groups.retain(|group| group.persons.is_empty());
        Ok(groups)
    }

    /// The groups that no other one has taken the place of.
    pub(super) fn open_groups(&self) -> Result<Vec<Group>, ClientError> {
        let states = self.snapshot()?.groups;
        let upgraded: Vec<_> = states
            .iter()
            .filter(|state| is_upgraded(state))
            .map(|state| hex::encode(&state.group_id))
            .collect();
        let mut groups = self.groups()?;
        groups.retain(|group| !upgraded.contains(&group.group_id));
        Ok(groups)
    }

    /// Takes the steps that the locked keys stopped at the next look.
    pub(in crate::client) fn resume_linked_syncs(&mut self) {
        let now = Instant::now();
        for sync in self
            .linked_syncs
            .values_mut()
            .filter(|sync| sync.needs_keys)
        {
            sync.at = now;
            sync.retry = FIRST_RETRY;
        }
    }

    /// Writes down which own devices are admins now, and forgets removals that
    /// are done.
    fn note_linked_leaves(
        &mut self,
        group: &Group,
        own: Option<&Person>,
    ) -> Result<(), ClientError> {
        let held = self.directory.linking.groups.get(&group.group_id);
        let mut leaves = held.cloned().unwrap_or_default();
        let own = own.map(Person::effective_devices).unwrap_or_default();
        let admins = own.iter().map(key).filter(|id| group.admins.contains(id));
        leaves.settled.extend(admins);
        let settled = leaves.settled.clone();
        leaves.invited.retain(|id| !settled.contains(id));
        leaves.to_remove.retain(|id| group.members.contains(id));
        if held != Some(&leaves) && (held.is_some() || leaves != Default::default()) {
            let groups = &mut self.directory.linking.groups;
            groups.insert(group.group_id.clone(), leaves);
            self.save()?;
        }
        Ok(())
    }

    /// Remembers which groups the devices in `removed` still have to leave. Only
    /// what this client saw counts: anyone can claim to have removed a device.
    pub(in crate::client) fn follow_links_in_groups(
        &mut self,
        added: &[Vec<u8>],
        removed: &[Vec<u8>],
    ) -> Result<(), ClientError> {
        let (added, removed): (Vec<_>, Vec<_>) = (
            added.iter().map(hex::encode).collect(),
            removed.iter().map(hex::encode).collect(),
        );
        for group in self.groups_of_devices()? {
            let inside: Vec<_> = removed
                .iter()
                .filter(|id| group.members.contains(id))
                .cloned()
                .collect();
            let groups = &mut self.directory.linking.groups;
            if let Some(leaves) = groups.get_mut(&group.group_id) {
                leaves.to_remove.retain(|id| !added.contains(id));
            }
            if !inside.is_empty() {
                let leaves = groups.entry(group.group_id).or_default();
                leaves.to_remove.extend(inside);
            }
        }
        self.save()
    }

    fn next_linked_step(
        &self,
        group: &Group,
        own: Option<&Person>,
    ) -> Result<Option<Step>, ClientError> {
        let me = key(&self.member_id());
        let may_act = group.admins.contains(&me) && group.members.contains(&me);
        if !may_act || group.dissolved || group.held.is_some() || group.change_pending {
            return Ok(None);
        }
        let leaves = self.directory.linking.groups.get(&group.group_id);
        let is_leaving = |id: &&String| leaves.is_some_and(|leaves| leaves.to_remove.contains(*id));
        let members = group.members.iter();
        let mut others = members.filter(|id| **id != group.owner && **id != me);
        if let Some(leaving) = others.find(is_leaving) {
            return Ok(Some(Step::Remove(leaving.clone())));
        }
        let Some(own) = own else {
            return Ok(None);
        };
        let current: Vec<_> = own.effective_devices().iter().map(key).collect();
        for device in own.effective_devices() {
            let id = key(&device);
            if leaves.is_some_and(|leaves| leaves.settled.contains(&id)) {
                continue;
            }
            let linker = own.linked_by(&device).map(|linker| key(&linker));
            let mut actors = linker.iter().chain(&group.admins);
            let actor = actors.find(|id| current.contains(id) && group.admins.contains(id));
            if actor != Some(&me) {
                continue;
            }
            if group.members.contains(&id) {
                return Ok(Some(Step::Promote(id)));
            }
            let is_invited = leaves.is_some_and(|leaves| leaves.invited.contains(&id));
            if !is_invited && self.chat_identity(&device)?.is_some() {
                return Ok(Some(Step::Add(id)));
            }
        }
        Ok(None)
    }

    /// Admins take turns at a removal, so two seldom commit the same one.
    fn linked_head_start(&self, group: &Group, step: &Step) -> Duration {
        let Step::Remove(leaving) = step else {
            return Duration::ZERO;
        };
        let me = key(&self.member_id());
        let mut staying = group.admins.iter().filter(|admin| *admin != leaving);
        let before = staying.position(|admin| *admin == me).unwrap_or_default();
        (ADMIN_STEP * before as u32).min(MAX_WAIT)
    }

    fn take_linked_step(&mut self, group: &Group, step: Step) -> Result<(), ClientError> {
        match step {
            Step::Remove(device) => {
                self.change_member(&group.group_id, &device, Kind::MemberRemoved)
            }
            Step::Promote(device) => {
                self.change_member(&group.group_id, &device, Kind::AdminPromoted)
            }
            Step::Add(device) => {
                let Some(identity) = self.chat_identity(&member(&device)?)? else {
                    return Ok(());
                };
                let state = self.active_group(&group.group_id)?;
                self.change_group(state, Kind::MemberAdded, identity.to_vec(), String::new())?;
                let groups = &mut self.directory.linking.groups;
                let leaves = groups.entry(group.group_id.clone()).or_default();
                leaves.invited.insert(device);
                self.save()
            }
        }
    }

    /// The root key of a device this one has an open chat with.
    fn chat_identity(&self, device: &MemberId) -> Result<Option<SigningPublicKey>, ClientError> {
        let states = self.snapshot()?.pairwise_contacts;
        let state = states
            .iter()
            .find(|state| state.member_id == device.as_bytes() && state.established);
        Ok(state.and_then(|state| SigningPublicKey::from_bytes(&state.identity).ok()))
    }

    /// `member` and the other devices of that linked person that have a chat with
    /// this one, or `member` alone.
    pub(in crate::client) fn devices_to_invite(
        &self,
        member: &Contact,
    ) -> Result<Vec<SigningPublicKey>, ClientError> {
        let chosen = self.member_identity(member, &self.snapshot()?.pairwise_contacts)?;
        let mut identities = vec![chosen];
        for device in self.linked_with(member)? {
            identities.extend(self.chat_identity(&device)?);
        }
        Ok(identities)
    }

    /// The user's other linked devices that a new group starts with.
    pub(in crate::client) fn own_devices_to_invite(
        &self,
    ) -> Result<Vec<SigningPublicKey>, ClientError> {
        let me = self.member_id();
        let own = self.own_linked()?.map(|own| own.effective_devices());
        let own = own.unwrap_or_default();
        let mut identities = Vec::new();
        for device in own.iter().filter(|device| **device != me) {
            identities.extend(self.chat_identity(device)?);
        }
        Ok(identities)
    }

    fn linked_with(&self, contact: &Contact) -> Result<Vec<MemberId>, ClientError> {
        let device = contact.member()?;
        let account = self.core.account_of(&device)?;
        let Some(account) = account.filter(|account| account.is_linked()) else {
            return Ok(Vec::new());
        };
        let person = self.core.person(&account.person_id())?;
        let devices = person.map(|person| person.effective_devices());
        let devices = devices.unwrap_or_default().into_iter();
        Ok(devices.filter(|other| *other != device).collect())
    }

    /// The user took `member_id` out of the group. The other devices of a
    /// contact who linked them go too, one change after the other.
    pub(in crate::client) fn remove_linked_with(
        &mut self,
        group_id: &str,
        member_id: &str,
    ) -> Result<(), ClientError> {
        let Some(contact) = self.directory.contact(member_id).cloned() else {
            return Ok(());
        };
        let others: Vec<_> = self.linked_with(&contact)?.iter().map(key).collect();
        let group = self.group(group_id)?;
        if !group.persons.is_empty() {
            return Ok(());
        }
        let members = group.members;
        let inside: Vec<_> = others
            .into_iter()
            .filter(|id| members.contains(id))
            .collect();
        if inside.is_empty() {
            return Ok(());
        }
        let groups = &mut self.directory.linking.groups;
        let leaves = groups.entry(group_id.to_owned()).or_default();
        leaves.to_remove.extend(inside);
        self.save()
    }
}

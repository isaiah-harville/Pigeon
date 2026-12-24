// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Keeps the devices of a group's persons in step with their device lists
//! (ADR 0018), and stops a group at a commit whose list no pinned key signed.

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use pigeon_core::{ClientCommand, GroupId, PersonId, SigningPublicKey, wire_proto as proto};

use super::group::member_hex;
use super::person_events::named;
use super::{Client, ClientError, Contact, GroupError, new_uuid, now_ms};
use crate::directory::{Account, conversation_id};
use crate::event::{EventBody, GroupDeviceChange, MemberRef, PersonEvent};

/// The leaves of a group of persons. The relay keeps one place of its 128.
pub(super) const MAX_GROUP_DEVICES: usize = pigeon_core::MAX_GROUP_MEMBERS - 1;

/// How long a device that may commit waits for each such device before it, so two
/// seldom commit the same change.
pub(super) const ADMIN_STEP: Duration = Duration::from_secs(10);
const MEMBER_STEP: Duration = Duration::from_secs(60);
pub(super) const MAX_WAIT: Duration = Duration::from_secs(10 * 60);
pub(super) const FIRST_RETRY: Duration = Duration::from_secs(5);

/// One person in a group whose members are persons.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupPerson {
    /// Their conversation id, the same for all of their devices.
    pub person_id: String,
    /// `None` for someone who is one device, with no account and no linked ones.
    pub account: Option<Account>,
    /// The devices of theirs in the group, by member id. Empty for a while
    /// when their only device was replaced.
    pub devices: Vec<String>,
    /// Devices on their list, or linked to theirs, that are not in the group
    /// yet. The client adds them when they answer.
    pub missing: Vec<String>,
    pub is_owner: bool,
    /// Every device of an admin is one.
    pub is_admin: bool,
    /// The device list held for them names every device they have here, or one of
    /// their linked devices said so. Until then only an admin says that these
    /// devices are theirs, and events name no person for them.
    pub is_confirmed: bool,
}

/// The change a group waits at. See [`PersonEvent::GroupHeld`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HeldChange {
    pub account: Account,
    /// Names the directory key, in hex. [`Client::refuse_group_change`] takes it.
    pub signer: String,
}

/// This user, as the core's group events name them.
pub(super) struct Members {
    pub(super) me: SigningPublicKey,
    pub(super) own_person: Option<PersonId>,
    /// Every device of this user's, by member id, if they are linked.
    pub(super) linked: Vec<String>,
}

impl Members {
    /// Who did something in a group, or `None` for this device itself.
    pub(super) fn other(&self, identity: &[u8], person_id: &[u8]) -> Option<MemberRef> {
        if identity == self.me.as_slice() {
            return None;
        }
        Some(MemberRef {
            member_id: member_hex(identity)?,
            person_id: shown_person(person_id),
            is_me: self.is_me(identity, person_id),
        })
    }

    /// Whether this user did it, on this device or another.
    pub(super) fn is_me(&self, identity: &[u8], person_id: &[u8]) -> bool {
        let own = self.own_person.as_ref();
        identity == self.me.as_slice()
            || own.is_some_and(|own| own.to_bytes() == person_id)
            || member_hex(identity).is_some_and(|id| self.linked.contains(&id))
    }
}

/// When a person in a group is looked at next.
pub(super) struct Sync {
    at: Instant,
    retry: Duration,
    /// The missing and the leaving devices. Other work starts over.
    work: [Vec<Vec<u8>>; 2],
    /// The last step stopped because the host's keys could not be read.
    needs_keys: bool,
}

/// What [`Client::sync_group_devices`] did.
#[derive(Default)]
pub(crate) struct Synced {
    pub(crate) took_step: bool,
    /// When to call it again.
    pub(crate) next: Option<Instant>,
    /// The first step that failed. It is tried again, and the others went on.
    pub(crate) failed: Option<ClientError>,
}

impl Synced {
    pub(super) fn wake_by(&mut self, at: Instant) {
        self.next = Some(self.next.map_or(at, |next| next.min(at)));
    }
}

pub(super) fn persons_of(state: &proto::GroupState) -> Vec<GroupPerson> {
    let person = |person: &proto::GroupPersonState| {
        let id = PersonId::from_bytes(&person.person_id).ok()?;
        Some(GroupPerson {
            person_id: conversation_id(&id),
            account: person
                .account
                .is_some()
                .then(|| named(&person.account).ok().map(|name| (&name).into()))
                .flatten(),
            devices: person
                .device_identities
                .iter()
                .filter_map(|device| member_hex(device))
                .collect(),
            missing: person.missing_member_ids.iter().map(hex::encode).collect(),
            is_owner: person.is_owner,
            is_admin: person.is_admin,
            is_confirmed: person.is_confirmed,
        })
    };
    state.persons.iter().filter_map(person).collect()
}

pub(super) fn held_change(held: &proto::HeldGroupCommit) -> Option<HeldChange> {
    Some(HeldChange {
        account: (&named(&held.account).ok()?).into(),
        signer: hex::encode(&held.signer_id),
    })
}

/// The person an event names, or `None` in a group of devices and while the
/// person is not confirmed.
pub(super) fn shown_person(person_id: &[u8]) -> Option<String> {
    PersonId::from_bytes(person_id)
        .ok()
        .map(|id| conversation_id(&id))
}

/// Reads an event about the devices of a group's persons.
pub(super) fn device_event(body: &proto::app_event::Body) -> Option<EventBody> {
    use proto::GroupPolicyChangeKind as Kind;
    use proto::app_event::Body;
    Some(EventBody::Person(match body {
        Body::GroupPolicyChanged(changed) => PersonEvent::GroupDeviceChanged {
            group_id: hex::encode(&changed.group_id),
            by: member_hex(&changed.actor_identity)?,
            person_id: shown_person(&changed.person_id)?,
            device: member_hex(&changed.subject_identity)?,
            change: match changed.kind() {
                Kind::DevicesChanged if changed.subject_removed => GroupDeviceChange::Removed,
                Kind::DevicesChanged => GroupDeviceChange::Joined,
                Kind::DeviceRejected => GroupDeviceChange::Rejected,
                _ => return None,
            },
        },
        Body::GroupCommitHeld(held) => {
            let change = held_change(held.held.as_ref()?)?;
            PersonEvent::GroupHeld {
                group_id: hex::encode(&held.group_id),
                account: change.account,
                signer: change.signer,
            }
        }
        Body::GroupDeviceNotAdded(left_out) => PersonEvent::GroupDeviceNotAdded {
            group_id: hex::encode(&left_out.group_id),
            person_id: shown_person(&left_out.person_id)?,
            device: hex::encode(&left_out.member_id),
        },
        _ => return None,
    }))
}

/// How long this device leaves a change to others. The person's own devices go
/// first, because the new one always has a chat with them, and then the admins'.
/// If none of those stays, any member may commit, so all of them take turns.
fn head_start(state: &proto::GroupState, person: &proto::GroupPersonState, me: &[u8]) -> Duration {
    if person.device_identities.iter().any(|device| device == me) {
        return Duration::ZERO;
    }
    let stays = |member: &&Vec<u8>| {
        let id = member_hex(member);
        let mut leaving = state.persons.iter().flat_map(|one| &one.leaving_member_ids);
        !leaving.any(|gone| Some(hex::encode(gone)) == id)
    };
    let place = |members: &[Vec<u8>]| {
        let mut staying = members.iter().filter(stays);
        staying.position(|member| member == me)
    };
    let members = &state.member_identities;
    let has_admin = state.admin_identities.iter().any(|admin| stays(&admin));
    let wait = match place(&state.admin_identities) {
        Some(before) => ADMIN_STEP * before as u32,
        None if has_admin => MEMBER_STEP * (place(members).unwrap_or_default() as u32 + 1),
        None => ADMIN_STEP * place(members).unwrap_or_default() as u32,
    };
    wait.min(MAX_WAIT)
}

/// Whether a group of people with this many devices each fits. `None` is
/// someone with no list.
pub(super) fn has_room(devices: &[Option<usize>]) -> bool {
    let known: Option<usize> = devices.iter().copied().sum();
    known.is_none_or(|leaves| leaves <= MAX_GROUP_DEVICES)
}

impl Client {
    pub(super) fn members(&self) -> Members {
        let own = self.core.own_account().ok().flatten();
        Members {
            me: self.public_identity(),
            own_person: own.map(|own| own.person_id()),
            linked: self.linked_ids(),
        }
    }

    /// The person this device is in the group as, once their list confirms it.
    #[cfg(feature = "history")]
    pub(super) fn own_group_person(&self, group_id: &[u8; 32]) -> Option<PersonId> {
        let me = self.public_identity();
        let groups = self.snapshot().ok()?.groups;
        let group = groups.iter().find(|group| group.group_id == group_id)?;
        let mut persons = group.persons.iter().filter(|person| person.is_confirmed);
        let own = persons.find(|person| {
            let mut devices = person.device_identities.iter();
            devices.any(|device| device == me.as_slice())
        })?;
        PersonId::from_bytes(&own.person_id).ok()
    }

    /// Keeps every group's devices in step with what is known of each person's.
    pub(crate) fn sync_group_devices(&mut self, now: Instant) -> Result<Synced, ClientError> {
        let mut synced = self.sync_listed_devices(now)?;
        self.sync_linked_devices(now, &mut synced)?;
        Ok(synced)
    }

    /// Takes the next step for each person whose devices in a group differ from
    /// their list, once its time has come by `now`.
    /// The core asks for one thing at most once a day, so a retry that finds
    /// nothing to do costs a look at the state.
    fn sync_listed_devices(&mut self, now: Instant) -> Result<Synced, ClientError> {
        if self.core.pinned_directory().is_err() && !self.directory.linking.is_on {
            return Ok(Synced::default());
        }
        let groups = self.snapshot()?.groups;
        let me = self.public_identity();
        let mut wanted = Vec::new();
        for state in &groups {
            for person in state.persons.iter().filter(|person| person.needs_sync) {
                let key = (state.group_id.clone(), person.person_id.clone());
                let work = [
                    person.missing_member_ids.clone(),
                    person.leaving_member_ids.clone(),
                ];
                let known = self.group_syncs.get(&key);
                if known.is_none_or(|sync| sync.work != work) {
                    let sync = Sync {
                        at: now + head_start(state, person, me.as_slice()),
                        retry: FIRST_RETRY,
                        work,
                        needs_keys: false,
                    };
                    self.group_syncs.insert(key.clone(), sync);
                }
                wanted.push(key);
            }
        }
        self.group_syncs.retain(|key, _| wanted.contains(key));
        let mut synced = Synced::default();
        for key in wanted {
            let sync = self.group_syncs.get_mut(&key);
            let Some(sync) = sync.filter(|sync| sync.at <= now) else {
                continue;
            };
            sync.at = now + sync.retry;
            sync.retry = (sync.retry * 2).min(MAX_WAIT);
            let done = self.sync_group_person(&key.0, &key.1);
            let needs_keys = done.as_ref().is_err_and(ClientError::needs_keys);
            if let Some(sync) = self.group_syncs.get_mut(&key) {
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
        synced.next = self.group_syncs.values().map(|sync| sync.at).min();
        Ok(synced)
    }

    /// Takes the steps that the locked keys stopped at the next look.
    pub(super) fn resume_group_syncs(&mut self) {
        self.resume_linked_syncs();
        let now = Instant::now();
        for sync in self.group_syncs.values_mut().filter(|sync| sync.needs_keys) {
            sync.at = now;
            sync.retry = FIRST_RETRY;
        }
    }

    fn sync_group_person(&mut self, group: &[u8], person: &[u8]) -> Result<(), ClientError> {
        let group = <[u8; 32]>::try_from(group).map_err(|_| pigeon_core::Error::InvalidKey)?;
        self.execute(ClientCommand::sync_group_devices(
            format!("sync-group-devices:{}", new_uuid()),
            GroupId::from_bytes(group),
            PersonId::from_bytes(person)?,
            now_ms(),
            self.advertised_relays(),
        )?)
    }

    /// Something arrived. It may be what a waiting step needs, such as a new
    /// device's answer or a member's request to an admin.
    pub(super) fn hasten_group_syncs(&mut self) {
        let soon = Instant::now() + FIRST_RETRY;
        for sync in self.group_syncs.values_mut() {
            if sync.retry > FIRST_RETRY {
                sync.at = sync.at.min(soon);
            }
        }
    }

    /// Fails when the group stopped at the entry it was just given, so the relay
    /// connection does not go past it. [`Client::group_relay_work`] then leaves
    /// the group out until it waits no more. A restarted client gives the core the
    /// entry once more, because the host may pin another key now.
    pub(super) fn refuse_held(&mut self, coordination_id: &[u8]) -> Result<(), ClientError> {
        let groups = self.snapshot()?.groups;
        let is_held = groups
            .iter()
            .any(|group| group.coordination_id == coordination_id && group.held_commit.is_some());
        if !is_held {
            return Ok(());
        }
        self.held_groups.insert(coordination_id.to_vec());
        Err(GroupError::Held.into())
    }

    /// The coordination ids of the groups that wait at an entry which the core has
    /// seen with the keys pinned now. A hold also ends when this device is added
    /// to the group again.
    pub(super) fn waiting_groups(&mut self, groups: &[proto::GroupState]) -> &BTreeSet<Vec<u8>> {
        self.held_groups.retain(|id| {
            let mut held = groups.iter().filter(|group| group.held_commit.is_some());
            held.any(|group| group.coordination_id == *id)
        });
        &self.held_groups
    }

    /// Refuses the change a group waits at, because its device list is signed
    /// with a key that the host's directory never had. The client drops the
    /// change with a security warning and the group goes on. If the change was
    /// good after all, the other members go on without this device until one of
    /// them adds it again. A later change with a list by the same key is held and
    /// raised again. `signer` is the [`HeldChange::signer`]; another one
    /// changes nothing.
    pub fn refuse_group_change(&mut self, group_id: &str, signer: &str) -> Result<(), ClientError> {
        let state = self.active_group(group_id)?;
        let id = <[u8; 32]>::try_from(state.group_id.as_slice())
            .map_err(|_| pigeon_core::Error::InvalidKey)?;
        let signer = hex::decode(signer).map_err(|_| pigeon_core::Error::InvalidKey)?;
        self.execute(ClientCommand::refuse_group_commit(
            format!("refuse-group-commit:{}", new_uuid()),
            GroupId::from_bytes(id),
            signer,
        )?)?;
        self.held_groups.remove(&state.coordination_id);
        Ok(())
    }

    /// Refuses a roster whose devices cannot all have a place in a group of
    /// persons. Someone with no list makes it a group of devices, unless they have
    /// no account, and then a device without a place gets
    /// [`PersonEvent::GroupDeviceNotAdded`].
    pub(super) fn check_group_room(&self, members: &[Contact]) -> Result<(), ClientError> {
        let Some(own) = self
            .core
            .own_account()?
            .filter(|own| !own.is_linked() && self.core.pinned_directory().is_ok())
        else {
            return Ok(());
        };
        let mut people = vec![own.person_id()];
        for member in members {
            let id = member.person_id()?;
            if !people.contains(&id) {
                people.push(id);
            }
        }
        let devices = people
            .iter()
            .map(|id| {
                let known = self.person(id)?.filter(|known| known.list().is_some());
                Ok(known.map(|known| known.effective_devices().len()))
            })
            .collect::<Result<Vec<_>, ClientError>>()?;
        if !has_room(&devices) {
            return Err(GroupError::TooManyMembers {
                max: MAX_GROUP_DEVICES,
            }
            .into());
        }
        Ok(())
    }

    /// Asks the host for the device list of everyone in the group whose copy is
    /// a day old, so a message reaches their new devices soon.
    pub(super) fn want_group_lists(
        &mut self,
        persons: &[proto::GroupPersonState],
    ) -> Result<(), ClientError> {
        for person in persons {
            self.want_lists(&PersonId::from_bytes(&person.person_id)?)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seconds(admins: &[u8], leaving: &[u8], me: u8) -> u64 {
        let keys: Vec<_> = (1..=4u8)
            .map(|seed| pigeon_core::SigningKeypair::from_seed(&[seed; 32]).public_key())
            .collect();
        let key = |seed: &u8| keys[usize::from(*seed) - 1].to_vec();
        let id = |seed: &u8| {
            pigeon_core::MemberId::of(&keys[usize::from(*seed) - 1])
                .as_bytes()
                .to_vec()
        };
        let person = proto::GroupPersonState {
            leaving_member_ids: leaving.iter().map(id).collect(),
            ..Default::default()
        };
        let state = proto::GroupState {
            member_identities: (1..=4).map(|seed| key(&seed)).collect(),
            admin_identities: admins.iter().map(key).collect(),
            persons: vec![person.clone()],
            ..Default::default()
        };
        head_start(&state, &person, &key(&me)).as_secs()
    }

    #[test]
    fn members_leave_a_change_to_the_admins_only_while_one_stays() {
        assert_eq!([1, 2, 3].map(|me| seconds(&[1, 2], &[], me)), [0, 10, 180]);
        assert_eq!([2, 3].map(|me| seconds(&[1, 2], &[1], me)), [0, 120]);
        assert_eq!([2, 3, 4].map(|me| seconds(&[1], &[1], me)), [0, 10, 20]);
        assert_eq!([1, 2].map(|me| seconds(&[], &[], me)), [0, 10]);
    }
}

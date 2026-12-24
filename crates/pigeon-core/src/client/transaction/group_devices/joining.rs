// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! How this client joins and starts groups of persons, and the device lists it
//! gives and takes on the way. Every list goes through the same check and into
//! the same store as one the host fetched.

use crate::Error;
use crate::client::transaction::PigeonClient;
use crate::client::transaction::checkpoint::find_stored_group;
use crate::client::transaction::group_invitation::{
    invitee_cannot_be_added, invitee_not_added_event,
};
use crate::client::transaction::persons::{self, Notices};
use crate::client::{AppEvent, ClientOutput};
use crate::directory::{DirectoryError, GroupList, HeldList, PersonId, PinnedDirectory};
use crate::group::{ChangeEvidence, FoundingPersons, PigeonGroupPolicy, PolicyError};
use crate::identity::{GroupJoinMaterial, GroupJoinRequest, LeafSupport, MemberId, SecureIdentity};
use crate::storage::{StateStore, TransactionalOpenMlsStorage};
use crate::wire::{PROTOCOL_VERSION, proto};

impl<S: StateStore, I: SecureIdentity> PigeonClient<S, I> {
    /// Whether a group with these members can be one of persons: this host
    /// pinned a directory, and each member's client can follow and showed the
    /// list of the account it names. Anyone else keeps it a group of devices.
    pub(in crate::client::transaction) fn can_found_persons(
        &self,
        state: &proto::ClientCheckpoint,
        materials: &[GroupJoinMaterial],
    ) -> Result<bool, Error> {
        if self.directory.is_none() {
            return Ok(false);
        }
        match self.founding_persons(state, materials) {
            Ok(_) => Ok(true),
            Err(Error::Directory(_) | Error::GroupPolicy(PolicyError::MemberCannotFollow)) => {
                Ok(false)
            }
            Err(error) => Err(error),
        }
    }

    pub(in crate::client::transaction) fn founding_persons(
        &self,
        state: &proto::ClientCheckpoint,
        materials: &[GroupJoinMaterial],
    ) -> Result<FoundingPersons, Error> {
        let mut lists = self.evidence_for(state, materials)?.lists;
        let own_account = self.own_support(state)?.person();
        if let Some(own) = own_account.map(PersonId::Account)
            && !lists.iter().any(|list| list.held().person_id() == own)
        {
            let list = self.list_naming(state, &own, &self.member_id()?)?;
            lists.push(list.ok_or(DirectoryError::NoList)?);
        }
        Ok(FoundingPersons {
            directory: self.pinned_directory()?.name().to_owned(),
            own_account,
            lists,
        })
    }

    /// Adds a member whose join material came in a chat. In a group of persons,
    /// one that cannot be added is given up and the host told why.
    pub(in crate::client::transaction) fn stage_answer_group_addition(
        &self,
        command_id: &str,
        material: &GroupJoinMaterial,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
    ) -> Result<bool, Error> {
        let Ok(stored) = find_stored_group(candidate, material.member_keys().group_id().as_bytes())
        else {
            return Ok(false);
        };
        let policy = PigeonGroupPolicy::decode(&stored.policy)?;
        let before = (candidate.clone(), output.clone());
        match self.stage_apply_group_addition_material(command_id, material, candidate, output) {
            Ok(false) if policy.persons().is_some() => {
                self.stage_apply_device_material(command_id, &policy, material, candidate, output)
            }
            Err(error) if policy.persons().is_some() && invitee_cannot_be_added(&error) => {
                (*candidate, *output) = before;
                let member = material.member_identity().to_vec();
                candidate.pending_group_additions.retain(|addition| {
                    addition.group_id != stored.group_id || addition.member_identity != member
                });
                output.events.push(invitee_not_added_event(
                    format!("{command_id}:invitee-not-added"),
                    &stored,
                    member,
                    &error,
                ));
                Ok(true)
            }
            settled => settled,
        }
    }

    /// This client's KeyPackage for the group `request` asks it into, with the
    /// account it belongs to when the group's directory is the one it pinned.
    pub(in crate::client::transaction) fn issue_join_material(
        &self,
        request: &GroupJoinRequest,
        candidate: &proto::ClientCheckpoint,
        storage: &mut TransactionalOpenMlsStorage,
    ) -> Result<GroupJoinMaterial, Error> {
        let is_same_directory = self
            .directory
            .as_ref()
            .is_some_and(|pinned| pinned.name() == request.directory());
        let support = if is_same_directory {
            self.own_support(candidate)?
        } else {
            LeafSupport::Devices
        };
        let material = GroupJoinMaterial::issue_with(
            &self.identity,
            request.requester_identity(),
            request.owner_identity(),
            request.group_id(),
            request.coordination_id(),
            support,
            storage,
        )?;
        let own = match support.person() {
            Some(own) => self.vouched_list(candidate, &PersonId::Account(own))?,
            None => None,
        };
        Ok(match own {
            Some(list) => material.with_list(list.held().signed().to_vec()),
            None => material,
        })
    }

    /// How this device joins a group of the pinned directory's persons.
    pub(in crate::client::transaction) fn own_support(
        &self,
        state: &proto::ClientCheckpoint,
    ) -> Result<LeafSupport, Error> {
        let own = persons::own_account(state)?.filter(|own| !own.is_linked());
        Ok(LeafSupport::Persons(own.map(|account| account.digest())))
    }

    /// Takes the device list a member sent with their join material.
    pub(in crate::client::transaction) fn stage_take_material_list(
        &self,
        command_id: &str,
        material: &GroupJoinMaterial,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
    ) -> Result<(), Error> {
        let Some(directory) = &self.directory else {
            return Ok(());
        };
        let Ok(list) = directory.verify(material.signed_list()) else {
            return Ok(());
        };
        if material.support()?.person() != digest_of(&list.person_id()) {
            return Ok(());
        }
        self.stage_take_group_list(
            &format!("{command_id}:member-list"),
            list,
            candidate,
            output,
        )
    }

    /// The directory to name in a join request for a group. A member of a version 4
    /// group is one device, so its leaf names no account.
    pub(in crate::client::transaction) fn directory_of(
        &self,
        policy: &PigeonGroupPolicy,
    ) -> Option<&PinnedDirectory> {
        self.directory
            .as_ref()
            .filter(|_| policy.persons().is_some())
    }

    /// Stores a verified list that came with a group change. One that is no
    /// newer than the list held changes nothing.
    pub(super) fn stage_take_group_list(
        &self,
        notice_id: &str,
        list: HeldList,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
    ) -> Result<(), Error> {
        let mut events = Vec::new();
        let mut notices = Notices {
            command_id: notice_id,
            events: &mut events,
        };
        let account = list.list().account().clone();
        let version = list.list().version();
        match self.stage_take_list(list, None, candidate, &mut notices) {
            Err(Error::Directory(DirectoryError::Conflict { .. })) => {
                persons::report_conflict(candidate, &account, version, None, &mut notices);
            }
            Ok(()) | Err(Error::Directory(_)) => {}
            Err(error) => return Err(error),
        }
        output.events.append(&mut events);
        Ok(())
    }

    /// The evidence for adding `materials` to a version 5 group: each person's
    /// device list, which must name the device now.
    pub(in crate::client::transaction) fn evidence_for(
        &self,
        state: &proto::ClientCheckpoint,
        materials: &[GroupJoinMaterial],
    ) -> Result<ChangeEvidence, Error> {
        let mut lists: Vec<GroupList> = Vec::new();
        for material in materials {
            let LeafSupport::Persons(claimed) = material.support()? else {
                return Err(PolicyError::MemberCannotFollow.into());
            };
            let Some(claimed) = claimed else {
                continue;
            };
            let id = PersonId::Account(claimed);
            let list = self
                .list_naming(state, &id, &MemberId::of(&material.member_identity()))?
                .ok_or(DirectoryError::NoList)?;
            if !lists.iter().any(|known| known.held().person_id() == id) {
                lists.push(list);
            }
        }
        Ok(ChangeEvidence::of_lists(lists))
    }

    /// The person's list, if it still stands for `device`.
    pub(in crate::client::transaction) fn list_naming(
        &self,
        state: &proto::ClientCheckpoint,
        id: &PersonId,
        device: &MemberId,
    ) -> Result<Option<GroupList>, Error> {
        let stands = self
            .person_in(state, id)?
            .is_some_and(|person| person.effective_devices().contains(device));
        if stands {
            self.vouched_list(state, id)
        } else {
            Ok(None)
        }
    }

    /// Asks the host for the list of each person in a group this client just
    /// was let into whose devices it cannot check yet, or whose list is out of date.
    pub(in crate::client::transaction) fn stage_want_group_lists(
        &self,
        command_id: &str,
        policy: &PigeonGroupPolicy,
        candidate: &proto::ClientCheckpoint,
        output: &mut ClientOutput,
    ) -> Result<(), Error> {
        let Some(persons) = policy.persons() else {
            return Ok(());
        };
        for (index, (id, person)) in persons.iter().enumerate() {
            let (Some(account), Some((version, _))) = (person.account(), person.list_stamp())
            else {
                continue;
            };
            let held = self.vouched_list(candidate, id)?;
            let is_current = held.is_some_and(|held| held.held().list().version() >= version);
            if is_current && self.is_confirmed(candidate, policy, id)? {
                continue;
            }
            output.events.push(AppEvent {
                inner: proto::AppEvent {
                    version: PROTOCOL_VERSION,
                    event_id: format!("{command_id}:list-wanted:{index}"),
                    body: Some(proto::app_event::Body::DeviceListWanted(
                        proto::DeviceListWanted {
                            account: Some(account.to_proto()),
                            version,
                        },
                    )),
                },
            });
        }
        Ok(())
    }

    /// Stores the lists a canonical change carried. The merge checked them.
    pub(in crate::client::transaction) fn stage_follow_group_change(
        &self,
        command_id: &str,
        evidence: ChangeEvidence,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
    ) -> Result<(), Error> {
        for (index, list) in evidence.lists.iter().enumerate() {
            self.stage_take_group_list(
                &format!("{command_id}:list:{index}"),
                list.held().clone(),
                candidate,
                output,
            )?;
        }
        Ok(())
    }
}

fn digest_of(id: &PersonId) -> Option<[u8; 32]> {
    match id {
        PersonId::Account(digest) => Some(*digest),
        PersonId::Device(_) => None,
    }
}

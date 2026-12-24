// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! The user's linked devices, and removing one.

use std::collections::BTreeSet;

use pigeon_core::{ClientCommand, ContactCard, MemberId};

use super::key;
use crate::client::{Client, ClientError, card, new_uuid};

/// One of this user's devices.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkedDevice {
    pub device: MemberId,
    /// The name on its card.
    pub name: String,
    /// The device that linked it, or `None` for the first one. That one may have
    /// been removed since.
    pub linked_by: Option<MemberId>,
    pub is_this_device: bool,
}

/// What removing a device did, and what it could not do.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Unlinked {
    /// The devices that were removed, the one asked for included.
    pub devices: Vec<MemberId>,
    /// Groups, by id, that one of them stays in and reads for now, because no
    /// device of the user's can take it out. If it owns a group of devices,
    /// nobody can. A host then offers [`Client::upgrade_group`], which leaves the
    /// device behind, if [`Client::group_upgrade`] is `Ready`, and a new group if
    /// it is not. In any other group an admin can. The app of an admin who reads
    /// linked devices does it by itself once it hears, so a host tells the user to
    /// ask the others. A group of linked people is here if this user is no admin
    /// of it, or if the device is still a person of its own there.
    pub still_in_groups: Vec<String>,
    /// Contacts, by member id, whose app never said that it reads linked
    /// devices, because it is older or has not written since. It may go on
    /// writing to a removed device, so a host names them.
    pub not_told: Vec<MemberId>,
}

impl Client {
    /// Shows people who linked their devices as one person, and allows linking
    /// here. A host calls it only if it shows [`PersonEvent::DevicesChanged`]: a
    /// contact can add a device at any time, and the user must see it. Without
    /// it a contact's new device is a contact of its own.
    ///
    /// It stays on from then, because this client must go on hearing which
    /// devices were removed. Calling it again does nothing.
    ///
    /// [`PersonEvent::DevicesChanged`]: crate::event::PersonEvent::DevicesChanged
    pub fn read_linked_devices(&mut self) -> Result<(), ClientError> {
        if !self.directory.linking.is_on {
            self.directory.linking.is_on = true;
            if let Err(error) = self.save() {
                self.directory.linking.is_on = false;
                return Err(error);
            }
        }
        self.core.read_linked_devices();
        Ok(())
    }

    pub(super) fn check_reads_linked_devices(&self) -> Result<(), ClientError> {
        if self.directory.linking.is_on {
            return Ok(());
        }
        Err(ClientError::NotAllowed(
            "call read_linked_devices before linking",
        ))
    }

    /// This user's devices, oldest first. Empty when this device is linked to no
    /// other, also after it was removed.
    pub fn linked_devices(&self) -> Result<Vec<LinkedDevice>, ClientError> {
        let me = self.member_id();
        let Some(own) = self.own_linked()? else {
            return Ok(Vec::new());
        };
        let devices = own.effective_devices();
        if !devices.contains(&me) {
            return Ok(Vec::new());
        }
        let named = |device: &MemberId| {
            let card = own.list().and_then(|list| list.card_of(device));
            card::sanitize_name(card.map_or("", |card| card.name()))
        };
        Ok(devices
            .into_iter()
            .map(|device| LinkedDevice {
                device,
                name: named(&device),
                linked_by: own.linked_by(&device),
                is_this_device: device == me,
            })
            .collect())
    }

    /// Removes `device` from this user's devices for good, for a lost phone or
    /// one the user gives away. It can be this device. What `device` linked, and
    /// what those linked, goes with it, except for `keep`: a thief may have linked
    /// one, so a host asks which of them are still the user's. Contacts stop
    /// writing to a removed device once they hear.
    pub fn unlink_device(
        &mut self,
        device: &MemberId,
        keep: &[MemberId],
    ) -> Result<Unlinked, ClientError> {
        let before: BTreeSet<_> = self.linked_member_ids()?;
        self.execute(ClientCommand::unlink_device(
            format!("unlink-device:{}", new_uuid()),
            *device,
            keep,
        )?)?;
        let left = self.own_linked()?.map(|own| own.effective_devices());
        let left = left.unwrap_or_default();
        let gone: Vec<_> = before
            .into_iter()
            .filter(|device| !left.contains(device))
            .collect();
        Ok(Unlinked {
            still_in_groups: self.groups_out_of_reach(&gone)?,
            not_told: self.core.contacts_not_reading_links()?,
            devices: gone,
        })
    }

    pub(in crate::client) fn linked_ids(&self) -> Vec<String> {
        let own = self.linked_member_ids().unwrap_or_default();
        own.iter().map(key).collect()
    }

    fn linked_member_ids(&self) -> Result<BTreeSet<MemberId>, ClientError> {
        let devices = self.own_linked()?.map(|own| own.effective_devices());
        Ok(devices.unwrap_or_default().into_iter().collect())
    }

    /// Groups that one of `gone` is in and no device of this user's can take it
    /// out of.
    fn groups_out_of_reach(&self, gone: &[MemberId]) -> Result<Vec<String>, ClientError> {
        let me = key(&self.member_id());
        let gone: Vec<_> = gone.iter().map(key).collect();
        let own: Vec<_> = self.linked_member_ids()?.iter().map(key).collect();
        let is_stuck = |group: &crate::client::Group| {
            let can_act = own.iter().any(|device| group.admins.contains(device));
            let mut inside = gone.iter().filter(|device| group.members.contains(device));
            inside.any(|device| {
                let is_out_of_reach = if group.persons.is_empty() {
                    group.owner == *device
                } else {
                    let mut persons = group.persons.iter();
                    !persons.any(|one| one.devices.contains(device) && one.devices.contains(&me))
                };
                is_out_of_reach || !can_act
            })
        };
        let groups = self.open_groups()?.into_iter();
        Ok(groups
            .filter(|group| !group.dissolved && is_stuck(group))
            .map(|group| group.group_id)
            .collect())
    }

    /// Gives the user's devices and contacts this device's card as it is now, if
    /// it is linked and the card changed.
    pub(in crate::client) fn keep_linked_card(&mut self) -> Result<(), ClientError> {
        let me = self.member_id();
        let Some(own) = self.own_linked()? else {
            return Ok(());
        };
        let card = ContactCard::decode(&self.card()?)?;
        let held = own.list().and_then(|list| list.card_of(&me));
        if held.is_none_or(|held| *held == card) {
            return Ok(());
        }
        self.execute(ClientCommand::set_linked_card(
            format!("set-linked-card:{}", new_uuid()),
            &card,
        )?)
    }
}

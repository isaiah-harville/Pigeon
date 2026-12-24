// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! The chat two devices link over, and what a newly linked device is told of
//! the people the user knows.

use pigeon_core::{ClientCommand, MemberId, Person};

use super::state::{Attempt, Owed, Side};
use super::{key, member};
use crate::card::VerifiedCard;
use crate::client::{Client, ClientError, Relationship, decisions, derived_uuid, new_uuid};

/// How many items may wait for a relay before more contacts are told of.
const MAX_WAITING_ITEMS: usize = 64;
const TOLD_AT_ONCE: usize = 32;

impl Client {
    /// This user with their linked devices, if they have any.
    pub(super) fn own_linked(&self) -> Result<Option<Person>, ClientError> {
        match self.core.own_account()?.filter(|own| own.is_linked()) {
            Some(own) => Ok(self.core.person(&own.person_id())?),
            None => Ok(None),
        }
    }

    /// The first device of this user's person, which is this one if it is
    /// linked to no other.
    pub(super) fn first_own_device(&self) -> Result<MemberId, ClientError> {
        match self.core.own_account()?.filter(|own| own.is_linked()) {
            Some(own) => member(own.account()),
            None => Ok(self.member_id()),
        }
    }

    /// Whether the two devices of `attempt` are one person's by now.
    pub(super) fn is_linked_through(&self, attempt: &Attempt) -> Result<bool, ClientError> {
        let (Some(own), Some(other)) = (self.own_linked()?, attempt.other()) else {
            return Ok(false);
        };
        let devices = own.effective_devices();
        Ok(devices.contains(&member(other)?) && devices.contains(&self.member_id()))
    }

    /// The device is no contact before the user confirms, so it learns nothing.
    pub(super) fn open_link_chat(&mut self, card: &VerifiedCard) -> Result<(), ClientError> {
        if self.core_relationship(&card.member_id)?.is_some() {
            return Ok(());
        }
        self.register_in_core(&new_uuid(), card, Relationship::OutgoingRequest)
    }

    pub(super) fn drop_link_chat(&mut self, device: &MemberId) -> Result<(), ClientError> {
        if self.find_by_member(device).is_some() || self.core_relationship(device)?.is_none() {
            return Ok(());
        }
        self.execute(ClientCommand::remove_pairwise_contact(
            format!("drop-link-chat:{}", new_uuid()),
            *device,
        )?)
    }

    /// A device of the user's own is no contact any more, if it was one.
    pub(in crate::client) fn forget_own_contacts(&mut self) -> Result<(), ClientError> {
        let Some(own) = self.own_linked()? else {
            return Ok(());
        };
        let own: Vec<_> = own.effective_devices().iter().map(key).collect();
        self.directory
            .contacts
            .retain(|contact| !own.contains(&contact.member_id));
        Ok(())
    }

    /// Two devices that were just linked tell each other of everyone the user
    /// knows. The new one tells the user's further devices too.
    pub(super) fn greet_linked_devices(
        &mut self,
        other: &str,
        side: &Side,
    ) -> Result<(), ClientError> {
        let me = self.member_id();
        let devices = match (side, self.own_linked()?) {
            (Side::New(_), Some(own)) => {
                let others = own.effective_devices().into_iter();
                others
                    .filter(|device| *device != me)
                    .map(|device| key(&device))
                    .collect()
            }
            _ => vec![other.to_owned()],
        };
        for device in devices {
            let owed = self.known_to_tell(&device);
            self.directory.linking.owed.insert(device, owed);
        }
        Ok(())
    }

    fn known_to_tell(&self, device: &str) -> Vec<Owed> {
        let contacts = self.directory.contacts.iter();
        let contacts = contacts
            .filter(|contact| {
                contact.relationship == Relationship::Contact && contact.member_id != device
            })
            .map(|contact| Owed::Contact(contact.member_id.clone()));
        let blocked = self.directory.blocked.iter();
        blocked
            .map(|blocked| Owed::Blocked(blocked.conversation_id()))
            .chain(contacts)
            .collect()
    }

    /// Tells newly linked devices of the next few people, while the relays take
    /// what is sent. Returns whether it told any.
    pub(in crate::client) fn tell_linked_devices(&mut self) -> Result<bool, ClientError> {
        let Some((device, owed)) = self.directory.linking.owed.first_key_value() else {
            return Ok(false);
        };
        let (device, owed) = (device.clone(), owed.clone());
        let to = member(&device)?;
        let is_own = self
            .own_linked()?
            .is_some_and(|own| own.effective_devices().contains(&to));
        if !is_own || owed.is_empty() {
            self.directory.linking.owed.remove(&device);
            self.save()?;
            return Ok(false);
        }
        if self.snapshot()?.pending_outbound.len() >= MAX_WAITING_ITEMS {
            return Ok(false);
        }
        let count = owed.len().min(TOLD_AT_ONCE);
        for one in &owed[..count] {
            self.tell_of_known(&to, one)?;
        }
        if let Some(left) = self.directory.linking.owed.get_mut(&device) {
            left.drain(..count);
        }
        self.save()?;
        Ok(true)
    }

    fn tell_of_known(&mut self, device: &MemberId, owed: &Owed) -> Result<(), ClientError> {
        let decision = match owed {
            Owed::Contact(member_id) => match self.directory.contact(member_id).cloned() {
                Some(contact) if contact.relationship == Relationship::Contact => {
                    Some((format!("contact:{member_id}"), self.accepted(&contact)?))
                }
                _ => None,
            },
            Owed::Blocked(id) => {
                let mut blocked = self.directory.blocked.iter();
                blocked
                    .find(|blocked| blocked.conversation_id() == *id)
                    .map(|blocked| (format!("blocked:{id}"), decisions::blocked(blocked)))
            }
        };
        let Some((name, decision)) = decision else {
            return Ok(());
        };
        let id = derived_uuid(format!("linked:{}:{name}", key(device)).as_bytes());
        self.execute(ClientCommand::tell_own_device(
            format!("tell-linked-device:{id}"),
            id,
            decision,
            self.advertised_relays(),
            Some(*device),
        )?)
    }
}

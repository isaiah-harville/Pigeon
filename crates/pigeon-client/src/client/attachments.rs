// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Where an attachment's blobs go, and the group relay signature that lets
//! a member store them. The upload itself is [`crate::attachment`].

use pigeon_core::{
    BlobPutAuthorization, GroupId, Person, PersonId, BLOB_LOCATOR_BYTES, MAX_GROUP_MEMBERS,
};

use super::{Client, ClientError, GroupError, Recipient};
use crate::attachment::AttachmentError;
use crate::group_relay::plan::tls_endpoint;

/// A group's relay and who reads what is stored there.
pub(crate) struct GroupBlobRoute {
    pub group_id: [u8; 32],
    /// `wss://`, as a pointer needs, also when the group names its relay by
    /// an `https://` URL.
    pub relay_url: String,
    /// Every device in the group but this one, those about to join, and at
    /// least one.
    pub readers: u32,
}

impl Client {
    /// The mailbox address of one of the recipient's devices and its card
    /// relays, the preferred one first. Every device of a person reads what is
    /// stored for one of them.
    pub(crate) fn blob_route(
        &self,
        recipient: &impl Recipient,
    ) -> Result<([u8; 32], Vec<String>), AttachmentError> {
        let named = recipient.recipient()?;
        let to = self.target(&named)?.to;
        let person = self.person(&to)?;
        let devices = match named {
            PersonId::Device(member) => vec![member],
            PersonId::Account(_) => person
                .as_ref()
                .map(Person::effective_devices)
                .unwrap_or_default(),
        };
        let chats = self.snapshot()?.pairwise_contacts;
        let open = devices.iter().find_map(|device| {
            let contact = self.find_by_member(device)?;
            let chat = chats
                .iter()
                .find(|chat| chat.member_id == device.as_bytes())?;
            let mailbox = <[u8; 32]>::try_from(chat.mailbox_address.as_slice()).ok()?;
            Some((mailbox, contact.relays_in_order()))
        });
        let listed = || {
            let list = person.as_ref()?.list()?;
            let card = devices.iter().find_map(|device| list.card_of(device))?;
            Some((card.mailbox_address(), card.relay_urls().to_vec()))
        };
        open.or_else(listed).ok_or(AttachmentError::NoRelay)
    }

    pub(crate) fn group_blob_route(&self, group_id: &str) -> Result<GroupBlobRoute, ClientError> {
        let state = self.active_group(group_id)?;
        let missing = state.persons.iter().map(|p| p.missing_member_ids.len());
        let devices = state.member_identities.len() + missing.sum::<usize>();
        let readers = devices.min(MAX_GROUP_MEMBERS).saturating_sub(1).max(1);
        Ok(GroupBlobRoute {
            group_id: state
                .group_id
                .as_slice()
                .try_into()
                .map_err(|_| ClientError::Core(pigeon_core::Error::Serialization))?,
            relay_url: tls_endpoint(&state.relay_url, "")
                .ok_or(ClientError::Group(GroupError::InvalidRelay))?,
            readers: readers as u32,
        })
    }

    /// This member's group capability signature for storing the blob
    /// `locator` for `readers` members.
    pub(crate) fn sign_group_blob_put(
        &self,
        group_id: GroupId,
        locator: [u8; BLOB_LOCATOR_BYTES],
        readers: u32,
    ) -> Result<BlobPutAuthorization, ClientError> {
        Ok(self.core.sign_group_blob_put(group_id, locator, readers)?)
    }
}

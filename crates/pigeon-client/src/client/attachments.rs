// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Where an attachment's blobs go, and the group relay signature that lets
//! a member store them. The upload itself is [`crate::attachment`].

use pigeon_core::{BlobPutAuthorization, GroupId, BLOB_LOCATOR_BYTES, MAX_GROUP_MEMBERS};

use super::{Client, ClientError, Contact, GroupError};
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
    /// The contact's mailbox address and their card relays, the preferred one
    /// first.
    pub(crate) fn blob_route(
        &self,
        contact: &Contact,
    ) -> Result<([u8; 32], Vec<String>), AttachmentError> {
        let member = contact.member().map_err(ClientError::from)?;
        let current = self
            .find_by_member(&member)
            .ok_or_else(|| ClientError::UnknownContact(contact.name.clone()))?;
        let recipient = self
            .snapshot()?
            .pairwise_contacts
            .into_iter()
            .find(|state| state.member_id == member.as_bytes())
            .and_then(|state| <[u8; 32]>::try_from(state.mailbox_address).ok())
            .ok_or(AttachmentError::NoRelay)?;
        Ok((recipient, current.relays_in_order()))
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

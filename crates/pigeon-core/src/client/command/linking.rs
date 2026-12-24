// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

use super::ClientCommand;
use crate::Error;
use crate::identity::{ContactCard, MemberId, Signature};
use crate::wire::proto;

impl ClientCommand {
    /// Tells a device in an open chat something about linking it.
    pub fn tell_linking_device(
        command_id: impl Into<String>,
        note_id: impl Into<String>,
        device: MemberId,
        note: proto::link_note::Body,
    ) -> Result<Self, Error> {
        Self::from_body(
            command_id.into(),
            proto::client_command::Body::TellLinkingDevice(proto::TellLinkingDevice {
                note_id: note_id.into(),
                member_id: device.as_bytes().to_vec(),
                note: Some(proto::LinkNote { body: Some(note) }),
            }),
        )
    }

    /// Agrees that `linked_by` links this device to the person whose first device
    /// is `first`, and tells it. This device never agrees to join another person.
    pub fn consent_to_link(
        command_id: impl Into<String>,
        note_id: impl Into<String>,
        linked_by: MemberId,
        first: MemberId,
    ) -> Result<Self, Error> {
        Self::from_body(
            command_id.into(),
            proto::client_command::Body::ConsentToLink(proto::ConsentToLink {
                note_id: note_id.into(),
                member_id: linked_by.as_bytes().to_vec(),
                first_member_id: first.as_bytes().to_vec(),
            }),
        )
    }

    /// Links the device that `card` names, which sent `consent`.
    pub fn link_device(
        command_id: impl Into<String>,
        card: &ContactCard,
        consent: &Signature,
        own_card: &ContactCard,
    ) -> Result<Self, Error> {
        Self::from_body(
            command_id.into(),
            proto::client_command::Body::LinkDevice(proto::LinkDevice {
                contact_card: card.encode(),
                consent_signature: consent.to_vec(),
                own_contact_card: own_card.encode(),
            }),
        )
    }

    /// Removes `device` from this user's linked devices for good. The devices it
    /// linked go too, but for those in `keep` and this one.
    pub fn unlink_device(
        command_id: impl Into<String>,
        device: MemberId,
        keep: &[MemberId],
    ) -> Result<Self, Error> {
        Self::from_body(
            command_id.into(),
            proto::client_command::Body::UnlinkDevice(proto::UnlinkDevice {
                member_id: device.as_bytes().to_vec(),
                kept_member_ids: keep.iter().map(|kept| kept.as_bytes().to_vec()).collect(),
            }),
        )
    }

    /// Gives this device's card to the devices and contacts of its person.
    pub fn set_linked_card(
        command_id: impl Into<String>,
        card: &ContactCard,
    ) -> Result<Self, Error> {
        Self::from_body(
            command_id.into(),
            proto::client_command::Body::SetLinkedCard(proto::SetLinkedCard {
                contact_card: card.encode(),
            }),
        )
    }
}

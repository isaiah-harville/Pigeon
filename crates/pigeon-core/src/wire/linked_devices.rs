// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Bounds on the commands and notes that link a device.

use super::person::{MAX_NAME_BYTES, check_length, check_note_id};
use super::{MAX_CONTACT_CARD_BYTES, MEMBER_ID_BYTES, check_bytes, check_count, proto};
use crate::Error;
use crate::identity::SIGNATURE_BYTES;
use proto::client_command::Body;

/// The QR code's secret, the nonces, and the commitment to one.
const LINK_SECRET_BYTES: usize = 32;
/// More than a person can have at one time.
const MAX_KEPT_DEVICES: usize = 16;

pub(super) fn validate_link_command(body: &Body) -> Result<(), Error> {
    let member = |id: &[u8]| check_length(id, &[MEMBER_ID_BYTES]);
    let card = |card: &[u8]| check_bytes(card.len(), MAX_CONTACT_CARD_BYTES, "contact card bytes");
    match body {
        Body::TellLinkingDevice(tell) => {
            check_note_id(&tell.note_id)?;
            member(&tell.member_id)?;
            validate_link_note(tell.note.as_ref().ok_or(Error::MalformedBundle)?)
        }
        Body::ConsentToLink(consent) => {
            check_note_id(&consent.note_id)?;
            member(&consent.member_id)?;
            member(&consent.first_member_id)
        }
        Body::WithdrawLinkConsent(_) => Ok(()),
        Body::LinkDevice(link) => {
            card(&link.contact_card)?;
            card(&link.own_contact_card)?;
            check_length(&link.consent_signature, &[SIGNATURE_BYTES])
        }
        Body::UnlinkDevice(unlink) => {
            member(&unlink.member_id)?;
            check_count(
                unlink.kept_member_ids.len(),
                MAX_KEPT_DEVICES,
                "kept devices",
            )?;
            unlink.kept_member_ids.iter().try_for_each(|id| member(id))
        }
        Body::SetLinkedCard(set) => card(&set.contact_card),
        _ => Err(Error::MalformedBundle),
    }
}

pub(crate) fn validate_link_note(note: &proto::LinkNote) -> Result<(), Error> {
    use proto::link_note::Body;
    let exactly = |bytes: &[u8], length: usize| {
        check_length(bytes, &[length]).map_err(|_| Error::MalformedBundle)
    };
    match note.body.as_ref().ok_or(Error::MalformedBundle)? {
        Body::Hello(hello) => {
            exactly(&hello.secret, LINK_SECRET_BYTES)?;
            exactly(&hello.first_member_id, MEMBER_ID_BYTES)?;
            exactly(&hello.commitment, LINK_SECRET_BYTES)?;
            check_bytes(hello.name.len(), MAX_NAME_BYTES, "device name")
        }
        Body::Challenge(nonce) | Body::Reveal(nonce) => exactly(nonce, LINK_SECRET_BYTES),
        Body::Consent(signature) => exactly(signature, SIGNATURE_BYTES),
        Body::Cancelled(_) | Body::Typed(_) => Ok(()),
        Body::Request(request) => {
            exactly(&request.secret, LINK_SECRET_BYTES)?;
            let card = &request.contact_card;
            check_bytes(card.len(), MAX_CONTACT_CARD_BYTES, "contact card bytes")
        }
    }
}

// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Bounds on the commands about persons, and on what their devices tell each
//! other.

use prost::Message;

use super::{
    MAX_CONTACT_CARD_BYTES, MAX_DIRECT_RELAY_URLS, MAX_LINKED_DEVICES_BYTES, MAX_RELAY_URL_BYTES,
    MAX_STABLE_ID_BYTES, MEMBER_ID_BYTES, check_bytes, check_count, proto,
    validate_direct_application,
};
use crate::Error;
use crate::attachment::AttachmentPointer;
use crate::directory::{AccountName, MAX_ACCOUNT_BYTES, MAX_DEVICE_LIST_BYTES};
use crate::identity::is_relay_url;
use proto::client_command::Body;

const PERSON_ID_BYTES: usize = 32;
pub(super) const MAX_NAME_BYTES: usize = 256;
/// Leaves room for what names each device's copy.
const MAX_SHARED_ID_BYTES: usize = 96;
/// The nonces of the code two devices show, and the commitment to one.
const HISTORY_NONCE_BYTES: usize = 32;
const HISTORY_TRANSFER_ID_BYTES: usize = 16;
const MAX_HISTORY_KEY_BYTES: usize = 64;

pub(super) fn validate_person_command(body: &Body) -> Result<(), Error> {
    match body {
        Body::SetOwnAccount(set) => check_bytes(set.account.len(), MAX_ACCOUNT_BYTES, "account id"),
        Body::ApplyDeviceList(apply) => {
            check_bytes(
                apply.signed_list.len(),
                MAX_DEVICE_LIST_BYTES,
                "device list bytes",
            )?;
            if apply.now_ms < 0 {
                return Err(Error::MalformedBundle);
            }
            check_length(&apply.vouched_member_id, &[0, MEMBER_ID_BYTES])
        }
        Body::SendToPerson(send) => {
            match send.to.as_ref().ok_or(Error::MalformedBundle)? {
                proto::send_to_person::To::MemberId(id) => check_length(id, &[MEMBER_ID_BYTES])?,
                proto::send_to_person::To::PersonId(id) => check_length(id, &[PERSON_ID_BYTES])?,
            }
            check_relays(&send.own_relay_urls)?;
            check_bytes(
                send.sender_contact_card.len(),
                MAX_CONTACT_CARD_BYTES,
                "sender contact card",
            )?;
            let application = send.application.as_ref().ok_or(Error::MalformedBundle)?;
            check_bytes(
                application.application_id.len(),
                MAX_SHARED_ID_BYTES,
                "message id",
            )?;
            validate_direct_application(application)
        }
        Body::AddPerson(add) => check_length(&add.person_id, &[PERSON_ID_BYTES]),
        Body::RemovePerson(remove) => check_length(&remove.person_id, &[PERSON_ID_BYTES]),
        Body::UnblockPerson(unblock) => check_length(&unblock.person_id, &[PERSON_ID_BYTES]),
        Body::RejectDevice(reject) => check_length(&reject.member_id, &[MEMBER_ID_BYTES]),
        Body::TellOwnDevices(tell) => {
            check_note_id(&tell.note_id)?;
            check_relays(&tell.own_relay_urls)?;
            check_length(&tell.only_member_id, &[0, MEMBER_ID_BYTES])?;
            validate_decision(tell.decision.as_ref().ok_or(Error::MalformedBundle)?)
        }
        Body::TellDeviceOfHistory(tell) => {
            check_note_id(&tell.note_id)?;
            check_relays(&tell.own_relay_urls)?;
            check_length(&tell.member_id, &[MEMBER_ID_BYTES])?;
            validate_history_note(tell.note.as_ref().ok_or(Error::MalformedBundle)?)
        }
        Body::WithdrawHistoryNotes(withdraw) => {
            check_length(&withdraw.member_id, &[MEMBER_ID_BYTES])?;
            withdraw
                .note_ids
                .iter()
                .try_for_each(|id| check_note_id(id))
        }
        _ => Err(Error::MalformedBundle),
    }
}

pub(crate) fn validate_device_note(note: &proto::DeviceNote) -> Result<(), Error> {
    check_note_id(&note.note_id)?;
    match note.body.as_ref().ok_or(Error::MalformedBundle)? {
        proto::device_note::Body::RejectedMemberId(member) => {
            check_length(member, &[MEMBER_ID_BYTES]).map_err(|_| Error::MalformedBundle)
        }
        proto::device_note::Body::MissedMessages(0) => Err(Error::MalformedBundle),
        proto::device_note::Body::MissedMessages(_) => Ok(()),
        proto::device_note::Body::Decision(decision) => validate_decision(decision),
        proto::device_note::Body::History(history) => validate_history_note(history),
    }
}

fn validate_history_note(note: &proto::HistoryNote) -> Result<(), Error> {
    use proto::history_note::Body;
    let exactly = |bytes: &[u8], length: usize| {
        check_length(bytes, &[length]).map_err(|_| Error::MalformedBundle)
    };
    match note.body.as_ref().ok_or(Error::MalformedBundle)? {
        Body::Hello(hello) => {
            check_bytes(hello.name.len(), MAX_NAME_BYTES, "device name")?;
            check_bytes(hello.model.len(), MAX_NAME_BYTES, "device model")?;
            exactly(&hello.commitment, HISTORY_NONCE_BYTES)
        }
        Body::Challenge(nonce) | Body::Reveal(nonce) => exactly(nonce, HISTORY_NONCE_BYTES),
        Body::AnsweredMemberId(member) => exactly(member, MEMBER_ID_BYTES),
        Body::Bundle(bundle) => {
            let entries = proto::AttachmentPointer::decode(bundle.entries.as_slice())
                .map_err(|_| Error::MalformedBundle)?;
            AttachmentPointer::from_proto(&entries)?;
            exactly(&bundle.transfer_id, HISTORY_TRANSFER_ID_BYTES)?;
            if bundle.sequence == 0 || bundle.key.is_empty() {
                return Err(Error::MalformedBundle);
            }
            check_bytes(bundle.key.len(), MAX_HISTORY_KEY_BYTES, "history key bytes")
        }
        Body::Taken(progress) | Body::Missing(progress) => {
            exactly(&progress.transfer_id, HISTORY_TRANSFER_ID_BYTES)?;
            if progress.sequence == 0 {
                return Err(Error::MalformedBundle);
            }
            Ok(())
        }
    }
}

fn validate_decision(decision: &proto::ContactDecision) -> Result<(), Error> {
    if decision.kind() == proto::ContactDecisionKind::Unspecified
        || decision.account.is_none() && decision.member_id.is_empty()
    {
        return Err(Error::MalformedBundle);
    }
    if let Some(account) = &decision.account {
        AccountName::from_proto(account).map_err(|_| Error::MalformedBundle)?;
    }
    check_length(&decision.member_id, &[0, MEMBER_ID_BYTES]).map_err(|_| Error::MalformedBundle)?;
    check_bytes(decision.name.len(), MAX_NAME_BYTES, "contact name")?;
    check_bytes(
        decision.linked_devices.len(),
        MAX_LINKED_DEVICES_BYTES,
        "linked device bytes",
    )?;
    check_bytes(
        decision.contact_card.len(),
        MAX_CONTACT_CARD_BYTES,
        "contact card bytes",
    )
}

pub(super) fn check_note_id(id: &str) -> Result<(), Error> {
    if id.is_empty() {
        return Err(Error::MalformedBundle);
    }
    check_bytes(id.len(), MAX_STABLE_ID_BYTES, "device note id")
}

pub(super) fn check_relays(urls: &[String]) -> Result<(), Error> {
    check_count(urls.len(), MAX_DIRECT_RELAY_URLS, "own relay urls")?;
    urls.iter()
        .try_for_each(|url| check_bytes(url.len(), MAX_RELAY_URL_BYTES, "relay url"))?;
    if urls.iter().all(|url| is_relay_url(url)) {
        Ok(())
    } else {
        Err(Error::MalformedBundle)
    }
}

pub(super) fn check_length(id: &[u8], allowed: &[usize]) -> Result<(), Error> {
    if allowed.contains(&id.len()) {
        Ok(())
    } else {
        Err(Error::InvalidKey)
    }
}

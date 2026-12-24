// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

use super::ClientCommand;
use crate::Error;
use crate::directory::PersonId;
use crate::identity::MemberId;
use crate::wire::proto;

impl ClientCommand {
    /// States that this device belongs to `account` of the pinned directory.
    pub fn set_own_account(
        command_id: impl Into<String>,
        account: impl Into<String>,
    ) -> Result<Self, Error> {
        Self::from_body(
            command_id.into(),
            proto::client_command::Body::SetOwnAccount(proto::SetOwnAccount {
                account: account.into(),
            }),
        )
    }

    /// Applies an encoded `SignedDeviceList`. `vouched` is the member the host
    /// vouched for under the account before it had a list, if any. `now_ms` is
    /// when the host fetched it.
    pub fn apply_device_list(
        command_id: impl Into<String>,
        signed_list: Vec<u8>,
        vouched: Option<MemberId>,
        now_ms: i64,
    ) -> Result<Self, Error> {
        Self::from_body(
            command_id.into(),
            proto::client_command::Body::ApplyDeviceList(proto::ApplyDeviceList {
                signed_list,
                vouched_member_id: vouched
                    .map_or_else(Vec::new, |member| member.as_bytes().to_vec()),
                now_ms,
            }),
        )
    }

    /// Sends `application` to every device of a person, and a copy to this
    /// user's other devices. A person of one device is a contact.
    /// `own_relay_urls` is where the devices whose chat this opens answer.
    /// `sender_contact_card` introduces this user to a device that does not
    /// know them.
    pub fn send_to_person(
        command_id: impl Into<String>,
        to: PersonId,
        application: proto::DirectApplication,
        own_relay_urls: Vec<String>,
        sender_contact_card: Vec<u8>,
    ) -> Result<Self, Error> {
        use proto::send_to_person::To;
        Self::from_body(
            command_id.into(),
            proto::client_command::Body::SendToPerson(proto::SendToPerson {
                to: Some(match to {
                    PersonId::Account(id) => To::PersonId(id.to_vec()),
                    PersonId::Device(member) => To::MemberId(member.as_bytes().to_vec()),
                }),
                application: Some(application),
                own_relay_urls,
                sender_contact_card,
            }),
        )
    }

    /// Makes someone whose device list this client holds a contact.
    pub fn add_person(command_id: impl Into<String>, person: PersonId) -> Result<Self, Error> {
        Self::from_body(
            command_id.into(),
            proto::client_command::Body::AddPerson(proto::AddPerson {
                person_id: account_id(person)?,
            }),
        )
    }

    /// Forgets a person and their chats. `block` also refuses every device
    /// they have or will have.
    pub fn remove_person(
        command_id: impl Into<String>,
        person: PersonId,
        block: bool,
    ) -> Result<Self, Error> {
        Self::from_body(
            command_id.into(),
            proto::client_command::Body::RemovePerson(proto::RemovePerson {
                person_id: account_id(person)?,
                block,
            }),
        )
    }

    pub fn unblock_person(command_id: impl Into<String>, person: PersonId) -> Result<Self, Error> {
        Self::from_body(
            command_id.into(),
            proto::client_command::Body::UnblockPerson(proto::UnblockPerson {
                person_id: account_id(person)?,
            }),
        )
    }

    /// Says that a device listed under this user's account is not theirs.
    pub fn reject_device(command_id: impl Into<String>, device: MemberId) -> Result<Self, Error> {
        Self::from_body(
            command_id.into(),
            proto::client_command::Body::RejectDevice(proto::RejectDevice {
                member_id: device.as_bytes().to_vec(),
            }),
        )
    }

    /// Tells this user's other devices what the user decided about a contact.
    pub fn tell_own_devices(
        command_id: impl Into<String>,
        note_id: impl Into<String>,
        decision: proto::ContactDecision,
        own_relay_urls: Vec<String>,
    ) -> Result<Self, Error> {
        Self::tell_own_device(command_id, note_id, decision, own_relay_urls, None)
    }

    /// As [`Self::tell_own_devices`], for one of them, or for all.
    pub fn tell_own_device(
        command_id: impl Into<String>,
        note_id: impl Into<String>,
        decision: proto::ContactDecision,
        own_relay_urls: Vec<String>,
        only: Option<MemberId>,
    ) -> Result<Self, Error> {
        Self::from_body(
            command_id.into(),
            proto::client_command::Body::TellOwnDevices(proto::TellOwnDevices {
                note_id: note_id.into(),
                decision: Some(decision),
                own_relay_urls,
                only_member_id: only.map_or_else(Vec::new, |member| member.as_bytes().to_vec()),
            }),
        )
    }

    /// Tells one of this user's other devices something about old messages.
    pub fn tell_device_of_history(
        command_id: impl Into<String>,
        note_id: impl Into<String>,
        device: MemberId,
        note: proto::history_note::Body,
        own_relay_urls: Vec<String>,
    ) -> Result<Self, Error> {
        Self::from_body(
            command_id.into(),
            proto::client_command::Body::TellDeviceOfHistory(proto::TellDeviceOfHistory {
                note_id: note_id.into(),
                member_id: device.as_bytes().to_vec(),
                note: Some(proto::HistoryNote { body: Some(note) }),
                own_relay_urls,
            }),
        )
    }

    /// Takes back notes about old messages to `device`, by the note ids they were
    /// told under. One that a relay has already is not recalled.
    pub fn withdraw_history_notes(
        command_id: impl Into<String>,
        device: MemberId,
        note_ids: Vec<String>,
    ) -> Result<Self, Error> {
        Self::from_body(
            command_id.into(),
            proto::client_command::Body::WithdrawHistoryNotes(proto::WithdrawHistoryNotes {
                member_id: device.as_bytes().to_vec(),
                note_ids,
            }),
        )
    }
}

fn account_id(person: PersonId) -> Result<Vec<u8>, Error> {
    match person {
        PersonId::Account(id) => Ok(id.to_vec()),
        PersonId::Device(_) => Err(Error::InvalidKey),
    }
}

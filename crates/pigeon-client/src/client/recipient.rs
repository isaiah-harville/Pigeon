// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Who a 1:1 message goes to. A message to someone with an account goes to
//! every device they have, and a copy goes to this user's other devices.

use pigeon_core::{DirectoryError, MemberId, PersonId, wire_proto as proto};

use super::{Client, ClientError, Contact, Relationship};

/// Someone a host can write to: a contact, or a person by their id. Writing to
/// one of a person's devices writes to the person.
pub trait Recipient {
    fn recipient(&self) -> Result<PersonId, ClientError>;
}

impl Recipient for Contact {
    fn recipient(&self) -> Result<PersonId, ClientError> {
        Ok(PersonId::Device(self.member()?))
    }
}

impl<T: Recipient + ?Sized> Recipient for &T {
    fn recipient(&self) -> Result<PersonId, ClientError> {
        (**self).recipient()
    }
}

impl Recipient for PersonId {
    fn recipient(&self) -> Result<PersonId, ClientError> {
        Ok(*self)
    }
}

/// A recipient the user may write to now.
pub(super) struct Target {
    pub(super) to: PersonId,
    pub(super) relationship: Relationship,
}

impl Client {
    pub(super) fn target(&self, recipient: &impl Recipient) -> Result<Target, ClientError> {
        let person = match recipient.recipient()? {
            PersonId::Device(member) => return self.target_of(&member),
            person => person,
        };
        let known = self.core.person(&person)?;
        let known = known.ok_or(pigeon_core::Error::from(DirectoryError::NoList))?;
        if !known
            .account()
            .is_some_and(|account| self.core.is_person_contact(account))
        {
            return Err(pigeon_core::Error::from(DirectoryError::NotAContact).into());
        }
        Ok(Target {
            to: person,
            relationship: Relationship::Contact,
        })
    }

    fn target_of(&self, member: &MemberId) -> Result<Target, ClientError> {
        let contact = self
            .find_by_member(member)
            .ok_or_else(|| ClientError::UnknownContact(hex::encode(member.as_bytes())))?;
        let person = match &contact.account {
            Some(account) if self.core.is_person_contact(&account.name()?) => {
                account.person_id()?
            }
            _ => self.person_behind(member)?,
        };
        Ok(Target {
            relationship: match person {
                PersonId::Account(_) => Relationship::Contact,
                PersonId::Device(_) => contact.relationship,
            },
            to: person,
        })
    }

    /// Who an answer to `member` goes to: the person it proved to be a device
    /// of, once they are a contact, or that device alone.
    pub(super) fn person_behind(&self, member: &MemberId) -> Result<PersonId, ClientError> {
        let own = self.core.own_account()?;
        Ok(self
            .core
            .account_of(member)?
            .filter(|account| Some(account) != own.as_ref() && self.core.is_person_contact(account))
            .map_or(PersonId::Device(*member), |account| account.person_id()))
    }

    /// The command that sends `application`. A client with no account that
    /// writes to someone with none sends exactly what it did before accounts.
    pub(super) fn direct_command(
        &self,
        to: &PersonId,
        application: proto::DirectApplication,
        sender_contact_card: Vec<u8>,
    ) -> Result<proto::client_command::Body, ClientError> {
        use proto::client_command::Body;
        use proto::send_to_person::To;
        let to = match to {
            PersonId::Device(member) if self.core.own_account()?.is_none() => {
                return Ok(Body::SendDirectApplication(proto::SendDirectApplication {
                    recipient_member_id: member.as_bytes().to_vec(),
                    application: Some(application),
                    sender_contact_card,
                }));
            }
            PersonId::Device(member) => To::MemberId(member.as_bytes().to_vec()),
            PersonId::Account(id) => To::PersonId(id.to_vec()),
        };
        Ok(Body::SendToPerson(proto::SendToPerson {
            to: Some(to),
            application: Some(application),
            own_relay_urls: self.advertised_relays(),
            sender_contact_card,
        }))
    }
}

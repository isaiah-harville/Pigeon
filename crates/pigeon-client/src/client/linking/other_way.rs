// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Linking when the device the user has cannot scan, such as a computer with no
//! camera. It shows the QR code, and the new device scans that. The rest is the
//! same handshake, with the code typed on the device that was scanned.

use pigeon_core::{MemberId, wire_proto as proto};
use proto::link_note::Body as Note;

use super::offer::{self, ShownBy};
use super::state::{Offer, Scan, Scanned, Secret, Side, Typing};
use super::{LIFETIME_MS, LinkOffer, key};
use crate::card::{self, VerifiedCard};
use crate::client::contact_steps::stopped_here;
use crate::client::device_code::{commitment, nonce};
use crate::client::{Client, ClientError, now_ms};

impl Client {
    /// Starts linking a new device to this one, which the user already has, when
    /// this one cannot scan. A host shows the text as a QR code for
    /// [`Client::scan_link_as_new`] on the new device. It works once, for five
    /// minutes, and calling this again replaces it. Nothing is linked before
    /// [`Client::confirm_link`].
    pub fn offer_link_as_existing(&mut self) -> Result<LinkOffer, ClientError> {
        self.check_reads_linked_devices()?;
        self.core.check_can_link(None)?;
        self.cancel_link()?;
        let secret = nonce()?;
        let text = offer::encode(ShownBy::Existing, &secret, &self.card()?);
        let expires_at_ms = self.start_attempt(Side::Waiting(secret))?;
        Ok(LinkOffer {
            text,
            expires_at_ms,
        })
    }

    /// Links this new device to the one whose QR code says `scanned`. The user
    /// types the code that this device shows on that one, and this one then joins
    /// that person and never another. Nothing is asked here, so a host calls it
    /// only where the user sets up a new device. It ends a link that was under way.
    ///
    /// Fails for a device that has contacts, groups, or blocked people, belongs to an account of a
    /// directory, is linked already, or was removed. A device in use links with
    /// [`Client::scan_link`] or [`Client::offer_link`].
    pub fn scan_link_as_new(&mut self, scanned: &str) -> Result<(), ClientError> {
        self.check_reads_linked_devices()?;
        let (secret, card) = offer::decode(ShownBy::Existing, scanned)?;
        if card.member_id == self.member_id() {
            return Err(ClientError::NotAllowed("that is this device's own code"));
        }
        if self.is_blocked(&key(&card.member_id)) {
            return Err(ClientError::NotAllowed(
                "you blocked that device; unblock it first",
            ));
        }
        self.core.check_can_be_linked(None)?;
        if !self.contacts().is_empty() || !self.blocked().is_empty() || !self.groups()?.is_empty() {
            return Err(ClientError::NotAllowed(
                "this device was used already; only one without contacts, groups, or blocked people joins by scanning",
            ));
        }
        self.cancel_link()?;
        self.start_attempt(Side::New(Box::new(Offer {
            secret,
            scanned: Some(Scanned {
                device: key(&card.member_id),
                name: card.name.clone(),
            }),
            linker: None,
        })))?;
        let request = proto::LinkRequest {
            secret: secret.to_vec(),
            contact_card: self.card()?,
        };
        let asked = self
            .open_link_chat(&card)
            .and_then(|()| self.tell_linking(&card.member_id, "request", Note::Request(request)));
        if asked.is_err() {
            self.end_attempt(false)?;
        }
        asked
    }

    /// Takes the first new device that has the secret of this one's QR code.
    pub(super) fn hear_link_request(
        &mut self,
        from: &MemberId,
        request: &proto::LinkRequest,
    ) -> Result<(), ClientError> {
        let Some(attempt) = &mut self.directory.linking.attempt else {
            return Ok(());
        };
        let secret = match &attempt.side {
            Side::Waiting(secret) if request.secret == secret => *secret,
            Side::Existing(scan) if scan.device == key(from) && scan.challenge.is_none() => {
                return match scan.typing.as_ref().map(|typing| typing.secret) {
                    Some(secret) => self.say_link_hello(from, &secret),
                    None => Ok(()),
                };
            }
            _ => return Ok(()),
        };
        let card = card::verify(&request.contact_card)?;
        if card.member_id != *from {
            return Ok(());
        }
        attempt.expires_at_ms = now_ms() + LIFETIME_MS;
        if self.check_new_device(&card).is_err() {
            let told =
                self.tell_linking(from, "cancelled", Note::Cancelled(proto::LinkCancelled {}));
            return match told {
                Err(error) if stopped_here(&error) => Err(error),
                _ => self.end_attempt(false),
            };
        }
        let scan = self.new_scan(
            &card,
            Some(Typing {
                secret,
                wrong_codes: 0,
                is_right: false,
            }),
        )?;
        self.step_attempt(|side| *side = Side::Existing(Box::new(scan)))?;
        self.say_link_hello(from, &secret)
    }

    pub(super) fn check_new_device(&self, card: &VerifiedCard) -> Result<(), ClientError> {
        let device = card.member_id;
        if device == self.member_id() {
            return Err(ClientError::NotAllowed("that is this device's own code"));
        }
        if self.is_blocked(&key(&device)) {
            return Err(ClientError::NotAllowed(
                "you blocked that device; unblock it first",
            ));
        }
        if self.core.account_of(&device)?.is_some() {
            return Err(ClientError::NotAllowed(
                "that device belongs to an account or to linked devices already",
            ));
        }
        self.core.check_can_link(Some(&device))?;
        if self
            .linked_devices()?
            .iter()
            .any(|linked| linked.device == device)
        {
            return Err(ClientError::NotAllowed(
                "that device is on your list already, but cancelled when it was linked; remove \
                 it, create a new identity on it, and link it again",
            ));
        }
        Ok(())
    }

    pub(super) fn new_scan(
        &self,
        card: &VerifiedCard,
        typing: Option<Typing>,
    ) -> Result<Scan, ClientError> {
        Ok(Scan {
            device: key(&card.member_id),
            name: card.name.clone(),
            card: card.encoded.clone(),
            first: key(&self.first_own_device()?),
            nonce: nonce()?,
            challenge: None,
            consent: None,
            typing,
        })
    }

    pub(super) fn say_link_hello(
        &mut self,
        device: &MemberId,
        secret: &Secret,
    ) -> Result<(), ClientError> {
        let Some(Side::Existing(scan)) =
            self.directory.linking.attempt.as_ref().map(|now| &now.side)
        else {
            return Ok(());
        };
        let first = super::member(&scan.first)?;
        let hello = proto::LinkHello {
            secret: secret.to_vec(),
            first_member_id: first.as_bytes().to_vec(),
            commitment: commitment(
                self.devices(&self.member_id(), device),
                first.as_bytes(),
                &scan.nonce,
            )
            .to_vec(),
            name: self.directory.name.clone(),
        };
        self.tell_linking(device, "hello", Note::Hello(hello))
    }
}

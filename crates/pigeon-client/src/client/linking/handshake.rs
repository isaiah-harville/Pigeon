// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! What the two devices tell each other while one links the other. Each note is
//! read again after a crash, so reading one twice does no more than once.

use pigeon_core::{MemberId, wire_proto as proto};
use proto::link_note::Body as Note;

use super::state::{Attempt, Linker, Offer, Scanned, Side};
use super::{LIFETIME_MS, key, member};
use crate::client::contact_steps::stopped_here;
use crate::client::device_code::{Nonce, commitment, nonce};
use crate::client::events::Reading;
use crate::client::{Client, ClientError, card, now_ms};

impl Client {
    pub(in crate::client) fn read_link_note(
        &mut self,
        received: &proto::LinkNoteReceived,
    ) -> Result<Reading, ClientError> {
        let from = MemberId::from_bytes(&received.sender_member_id)?;
        self.drop_expired_link()?;
        let note = received.note.as_ref().and_then(|note| note.body.as_ref());
        let heard = match note {
            Some(Note::Request(request)) => self.hear_link_request(&from, request),
            Some(Note::Hello(hello)) => self.hear_link_hello(&from, hello),
            Some(Note::Challenge(challenge)) => self.hear_link_challenge(&from, challenge),
            Some(Note::Reveal(nonce)) => self.hear_link_reveal(&from, nonce),
            Some(Note::Typed(_)) => self.hear_code_typed(&from),
            Some(Note::Consent(signature)) => self.hear_link_consent(&from, signature),
            Some(Note::Cancelled(_)) => self.hear_link_cancelled(&from),
            None => Ok(()),
        };
        match heard {
            Err(error) if stopped_here(&error) => Err(error),
            _ => Ok(Reading::NOTHING),
        }
    }

    /// Answers the first device that has the secret of the QR code.
    fn hear_link_hello(
        &mut self,
        from: &MemberId,
        hello: &proto::LinkHello,
    ) -> Result<(), ClientError> {
        let Some(offer) = self.offer() else {
            return Ok(());
        };
        let is_scanned = |scanned: &Scanned| scanned.device == key(from);
        if hello.secret != offer.secret || !offer.scanned.as_ref().is_none_or(is_scanned) {
            return Ok(());
        }
        let challenge = match &offer.linker {
            Some(linker) if linker.device == key(from) => linker.challenge,
            Some(_) => return Ok(()),
            None => {
                let linker = Linker {
                    device: key(from),
                    name: card::sanitize_name(&hello.name),
                    first: hex::encode(&hello.first_member_id),
                    commitment: hello
                        .commitment
                        .as_slice()
                        .try_into()
                        .map_err(|_| pigeon_core::Error::MalformedBundle)?,
                    challenge: nonce()?,
                    revealed: None,
                    wrong_codes: 0,
                    agreed: false,
                };
                let (challenge, first) = (linker.challenge, member(&linker.first)?);
                self.step_attempt(|side| {
                    if let Side::New(offer) = side {
                        offer.linker = Some(linker);
                    }
                })?;
                if let Some(attempt) = &mut self.directory.linking.attempt {
                    attempt.expires_at_ms = now_ms() + LIFETIME_MS;
                }
                self.save()?;
                if self.core.check_can_be_linked(Some(&first)).is_err() {
                    return self.cancel_link();
                }
                challenge
            }
        };
        self.tell_linking(from, "challenge", Note::Challenge(challenge.to_vec()))
    }

    /// Opens this device's commitment, for the first challenge only.
    fn hear_link_challenge(
        &mut self,
        from: &MemberId,
        challenge: &[u8],
    ) -> Result<(), ClientError> {
        let Some(Attempt {
            side: Side::Existing(scan),
            ..
        }) = &self.directory.linking.attempt
        else {
            return Ok(());
        };
        let Ok(challenge) = Nonce::try_from(challenge) else {
            return Ok(());
        };
        if scan.device != key(from) || scan.challenge.is_some_and(|held| held != challenge) {
            return Ok(());
        }
        let nonce = scan.nonce;
        if scan.challenge.is_none() {
            self.step_attempt(|side| {
                if let Side::Existing(scan) = side {
                    scan.challenge = Some(challenge);
                }
            })?;
        }
        self.tell_linking(from, "reveal", Note::Reveal(nonce.to_vec()))
    }

    /// The other device opened its commitment. One that does not fit is a try
    /// at another code, so the link is over.
    fn hear_link_reveal(&mut self, from: &MemberId, nonce: &[u8]) -> Result<(), ClientError> {
        let me = self.member_id();
        let Some(linker) = self
            .linker()
            .filter(|linker| linker.device == key(from))
            .cloned()
        else {
            return Ok(());
        };
        let Ok(nonce) = Nonce::try_from(nonce) else {
            return Ok(());
        };
        if linker.revealed.is_some() {
            return Ok(());
        }
        let first = member(&linker.first)?;
        if commitment(self.devices(from, &me), first.as_bytes(), &nonce) != linker.commitment {
            return self.cancel_link();
        }
        self.step_attempt(|side| {
            if let Side::New(offer) = side {
                offer.linker.iter_mut().for_each(|linker| {
                    linker.revealed = Some(nonce);
                });
            }
        })
    }

    /// The user typed the code that this new device shows on the one it scanned.
    fn hear_code_typed(&mut self, from: &MemberId) -> Result<(), ClientError> {
        let is_scanned = self.offer().is_some_and(|offer| offer.scanned.is_some());
        let linker = self.linker().filter(|linker| {
            is_scanned && linker.device == key(from) && linker.revealed.is_some() && !linker.agreed
        });
        match linker.cloned() {
            Some(linker) => self.agree_to_link(&linker),
            None => Ok(()),
        }
    }

    /// The code was typed, and the new device agreed. The core checks the signature
    /// when the user confirms.
    fn hear_link_consent(&mut self, from: &MemberId, signature: &[u8]) -> Result<(), ClientError> {
        let Some(Attempt {
            side: Side::Existing(scan),
            ..
        }) = &self.directory.linking.attempt
        else {
            return Ok(());
        };
        if scan.device != key(from) || scan.challenge.is_none() || scan.consent.is_some() {
            return Ok(());
        }
        let signature = signature.to_vec();
        self.step_attempt(|side| {
            if let Side::Existing(scan) = side {
                scan.consent = Some(signature);
            }
        })
    }

    fn hear_link_cancelled(&mut self, from: &MemberId) -> Result<(), ClientError> {
        let Some(attempt) = &self.directory.linking.attempt else {
            return Ok(());
        };
        if attempt.other() != Some(key(from).as_str()) {
            return Ok(());
        }
        let linked = self.is_linked_through(attempt)?;
        if !linked {
            self.withdraw_consent()?;
        }
        self.end_attempt(linked)
    }

    /// The core took in that this device is one of the person's now.
    pub(in crate::client) fn read_joined_linked(&mut self) -> Result<Reading, ClientError> {
        let attempt = self.directory.linking.attempt.as_ref();
        if attempt.is_some_and(Attempt::waits_for_other) {
            self.end_attempt(true)?;
        } else {
            self.forget_own_contacts()?;
            self.save()?;
        }
        Ok(Reading::NOTHING)
    }

    pub(super) fn offer(&self) -> Option<&Offer> {
        match &self.directory.linking.attempt.as_ref()?.side {
            Side::New(offer) => Some(offer),
            Side::Waiting(_) | Side::Existing(_) => None,
        }
    }
}

// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Linking devices with no directory (ADR 0023). The new device shows a QR
//! code, one that the user already has scans it, the user types a code from
//! that one into the new one, and then confirms on the one they had.

mod contacts;
mod devices;
mod groups;
mod handshake;
mod locked;
mod offer;
mod state;

use pigeon_core::{
    ClientCommand, ContactCard, LinkNotesFrom, MemberId, PersonId, Signature,
    wire_proto::{self as proto, link_note::Body as Note},
};

pub use self::devices::{LinkedDevice, Unlinked};
pub(crate) use self::groups::Sync;
pub(crate) use self::locked::HeldNote;
use self::locked::unless_locked;
pub(crate) use self::state::Linking;
use self::state::{Attempt, Linker, Offer, Scan, Side};
use super::device_code::{self, Devices, LINKING, commitment, nonce};
use super::{Client, ClientError, derived_uuid, new_uuid, now_ms};

/// How long the QR code is good for, and the steps after the scan.
const LIFETIME_MS: i64 = 5 * 60 * 1000;
const MAX_WRONG_CODES: u32 = 3;
const NO_LINK: ClientError = ClientError::NotAllowed("no device is being linked");

/// What a new device shows as a QR code.
#[derive(Clone, PartialEq, Eq)]
pub struct LinkOffer {
    /// Whoever sees it can try to link this device, so a host shows it on the
    /// screen only, and never logs, copies, or sends it.
    pub text: String,
    pub expires_at_ms: i64,
}

/// Where linking stands on this device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingLink {
    /// The other device, or `None` while nobody scanned this one's code.
    pub device: Option<MemberId>,
    /// What the other device says it is called. Anyone can choose it.
    pub name: String,
    pub step: LinkStep,
    pub expires_at_ms: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinkStep {
    /// The other device has not answered yet.
    Connecting,
    /// On the device the user had: show this code, and ask them to type it on
    /// the new one.
    ShowCode(String),
    /// On the new device: ask for the code, for [`Client::enter_link_code`].
    EnterCode,
    /// On the device the user had: ask whether to link the other one, for
    /// [`Client::confirm_link`].
    Confirm,
    /// On the new device: the other one asks its user to confirm.
    Finishing,
}

impl Client {
    /// Starts linking this new device to one the user already has. A host shows
    /// the text as a QR code. It works once, for five minutes, and calling this
    /// again replaces it.
    ///
    /// Fails for a device that belongs to an account of a directory, is linked
    /// already, or was removed.
    pub fn offer_link(&mut self) -> Result<LinkOffer, ClientError> {
        self.check_reads_linked_devices()?;
        self.core.check_can_be_linked(None)?;
        self.cancel_link()?;
        let secret = nonce()?;
        let text = offer::encode(&secret, &self.card()?);
        let offer = Offer {
            secret,
            linker: None,
        };
        let expires_at_ms = self.start_attempt(Side::New(offer))?;
        Ok(LinkOffer {
            text,
            expires_at_ms,
        })
    }

    /// Starts linking the new device whose QR code says `scanned`, on a device
    /// that the user already has. Nothing is linked before
    /// [`Client::confirm_link`]. It ends a link that was under way.
    pub fn scan_link(&mut self, scanned: &str) -> Result<(), ClientError> {
        self.check_reads_linked_devices()?;
        let (secret, card) = offer::decode(scanned)?;
        let device = card.member_id;
        if device == self.member_id() {
            return Err(ClientError::NotAllowed("that is this device's own code"));
        }
        let key = key(&device);
        if self.is_blocked(&key) {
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
        self.cancel_link()?;
        let first = self.first_own_device()?;
        let nonce = nonce()?;
        let commitment = commitment(
            self.devices(&self.member_id(), &device),
            first.as_bytes(),
            &nonce,
        );
        self.start_attempt(Side::Existing(Box::new(Scan {
            device: key,
            name: card.name.clone(),
            card: card.encoded.clone(),
            first: hex::encode(first.as_bytes()),
            nonce,
            challenge: None,
            consent: None,
        })))?;
        let hello = proto::LinkHello {
            secret: secret.to_vec(),
            first_member_id: first.as_bytes().to_vec(),
            commitment: commitment.to_vec(),
            name: self.directory.name.clone(),
        };
        let greeted = self
            .open_link_chat(&card)
            .and_then(|()| self.tell_linking(&device, "hello", Note::Hello(hello)));
        if greeted.is_err() {
            self.end_attempt(false)?;
        }
        greeted
    }

    /// Takes the code that the other device shows, on the new one. After three
    /// wrong ones the link is over. With the right one this device agrees to
    /// be one of that person's, and never joins another person after that.
    pub fn enter_link_code(&mut self, code: &str) -> Result<(), ClientError> {
        self.drop_expired_link()?;
        let me = self.member_id();
        let Some((linker, revealed)) = self.linker().and_then(|linker| {
            let revealed = linker.revealed.filter(|_| !linker.agreed)?;
            Some((linker.clone(), revealed))
        }) else {
            return Err(ClientError::NotAllowed(
                "no code is asked for now; see `pending_link`",
            ));
        };
        let (device, first) = (member(&linker.device)?, member(&linker.first)?);
        let shown = device_code::code(
            self.devices(&device, &me),
            &PersonId::of_linked(&first),
            &revealed,
            &linker.challenge,
        );
        if !device_code::is_same(&shown, code) {
            return self.count_wrong_code();
        }
        let id = self.note_id("consent")?;
        self.execute(ClientCommand::consent_to_link(
            format!("consent-to-link:{id}"),
            id,
            device,
            first,
        )?)?;
        self.step_attempt(|side| {
            if let Side::New(Offer {
                linker: Some(linker),
                ..
            }) = side
            {
                linker.agreed = true;
            }
        })
    }

    fn count_wrong_code(&mut self) -> Result<(), ClientError> {
        let Some(Attempt {
            side: Side::New(Offer {
                linker: Some(linker),
                ..
            }),
            ..
        }) = &mut self.directory.linking.attempt
        else {
            return Err(NO_LINK);
        };
        linker.wrong_codes += 1;
        if linker.wrong_codes < MAX_WRONG_CODES {
            self.save()?;
            return Err(ClientError::NotAllowed(
                "that is not the code the other device shows",
            ));
        }
        self.cancel_link()?;
        Err(ClientError::NotAllowed(
            "that was the third wrong code; show a new QR code to try again",
        ))
    }

    /// The user confirmed that `device`, which [`Client::pending_link`] named,
    /// is theirs. It becomes one of their devices, and the client tells the
    /// others and every contact. A host asks for the passcode or biometrics
    /// first. Fails before the code was typed on the new device.
    pub fn confirm_link(&mut self, device: &MemberId) -> Result<(), ClientError> {
        self.drop_expired_link()?;
        let scan = match &self.directory.linking.attempt {
            Some(Attempt {
                side: Side::Existing(scan),
                ..
            }) if scan.device == key(device) => scan.clone(),
            _ => return Err(NO_LINK),
        };
        let consent = scan.consent.as_ref().ok_or(ClientError::NotAllowed(
            "type the code on the new device first",
        ))?;
        let linked = self.execute(ClientCommand::link_device(
            format!("link-device:{}", new_uuid()),
            &ContactCard::decode(&scan.card)?,
            &Signature::from_bytes(consent)?,
            &ContactCard::decode(&self.card()?)?,
        )?);
        match linked {
            Err(error) if super::contact_steps::stopped_here(&error) => return Err(error),
            Err(error) => {
                self.cancel_link()?;
                return Err(error);
            }
            Ok(()) => {}
        }
        self.end_attempt(true)
    }

    /// Where linking stands, or `None` when no device is being linked here. A
    /// host asks after it read the pending events, which bring the other device's
    /// answers. Once a link is over, [`Client::linked_devices`] says whether it
    /// worked.
    pub fn pending_link(&mut self) -> Result<Option<PendingLink>, ClientError> {
        unless_locked(self.drop_expired_link())?;
        if self.link_deadline_ms().is_some_and(|end| end <= now_ms()) {
            return Ok(None);
        }
        let Some(attempt) = &self.directory.linking.attempt else {
            return Ok(None);
        };
        let (name, step) = match &attempt.side {
            Side::New(Offer { linker: None, .. }) => (String::new(), LinkStep::Connecting),
            Side::New(Offer {
                linker: Some(linker),
                ..
            }) => {
                let step = match (linker.agreed, linker.revealed) {
                    (true, _) => LinkStep::Finishing,
                    (false, Some(_)) => LinkStep::EnterCode,
                    (false, None) => LinkStep::Connecting,
                };
                (linker.name.clone(), step)
            }
            Side::Existing(scan) => (scan.name.clone(), self.step_of(scan)?),
        };
        Ok(Some(PendingLink {
            device: attempt.other().map(member).transpose()?,
            name,
            step,
            expires_at_ms: attempt.expires_at_ms,
        }))
    }

    fn step_of(&self, scan: &Scan) -> Result<LinkStep, ClientError> {
        Ok(match (&scan.consent, scan.challenge) {
            (Some(_), _) => LinkStep::Confirm,
            (None, None) => LinkStep::Connecting,
            (None, Some(challenge)) => LinkStep::ShowCode(device_code::code(
                self.devices(&self.member_id(), &member(&scan.device)?),
                &PersonId::of_linked(&member(&scan.first)?),
                &scan.nonce,
                &challenge,
            )),
        })
    }

    /// Ends the link that is under way, on either device, and tells the other
    /// one. Does nothing when there is none.
    pub fn cancel_link(&mut self) -> Result<(), ClientError> {
        let Some(attempt) = &self.directory.linking.attempt else {
            return Ok(());
        };
        if self.is_linked_through(attempt)? {
            return self.end_attempt(true);
        }
        self.withdraw_consent()?;
        let Some(attempt) = &self.directory.linking.attempt else {
            return Ok(());
        };
        if let Some(other) = attempt.other() {
            let other = member(other)?;
            let id = self.note_id("cancelled")?;
            let told = self.execute(ClientCommand::cancel_link(
                format!("link-note:{id}"),
                id,
                other,
                self.find_by_member(&other).is_none(),
            )?);
            match told {
                Err(error) if super::contact_steps::stopped_here(&error) => return Err(error),
                _ => {}
            }
        }
        self.end_attempt(false)
    }

    /// Comes before the note, so that no crash between the two leaves the
    /// consent open.
    fn withdraw_consent(&mut self) -> Result<(), ClientError> {
        if self.offer().is_none() {
            return Ok(());
        }
        self.execute(ClientCommand::withdraw_link_consent(format!(
            "withdraw-link-consent:{}",
            new_uuid()
        ))?)
    }

    /// Whether the time ran out, and it was dropped now. A new device that
    /// agreed waits on: the other one may have linked it already.
    pub(super) fn drop_expired_link(&mut self) -> Result<bool, ClientError> {
        let is_over = self.link_deadline_ms().is_some_and(|end| end <= now_ms());
        if is_over {
            self.cancel_link()?;
        }
        Ok(is_over)
    }

    pub(super) fn link_deadline_ms(&self) -> Option<i64> {
        let attempt = self.directory.linking.attempt.as_ref()?;
        (!attempt.waits_for_other()).then_some(attempt.expires_at_ms)
    }

    /// After a restart the QR code is gone from the screen, so a link that was
    /// under way is over, unless this device agreed to it.
    pub(super) fn resume_link(&mut self) -> Result<(), ClientError> {
        let attempt = self.directory.linking.attempt.as_mut();
        if let Some(attempt) = attempt.filter(|attempt| !attempt.waits_for_other()) {
            attempt.expires_at_ms = 0;
            unless_locked(self.drop_expired_link())?;
        }
        self.listen_for_link();
        Ok(())
    }

    fn start_attempt(&mut self, side: Side) -> Result<i64, ClientError> {
        let expires_at_ms = now_ms() + LIFETIME_MS;
        self.directory.linking.attempt = Some(Attempt {
            id: new_uuid(),
            expires_at_ms,
            side,
        });
        self.save()?;
        self.listen_for_link();
        Ok(expires_at_ms)
    }

    /// Changes the attempt to its next step.
    fn step_attempt(&mut self, change: impl FnOnce(&mut Side)) -> Result<(), ClientError> {
        if let Some(attempt) = &mut self.directory.linking.attempt {
            change(&mut attempt.side);
        }
        self.save()?;
        self.listen_for_link();
        Ok(())
    }

    /// Forgets the attempt. The chat with a device that was not linked goes,
    /// unless it is a contact as well.
    fn end_attempt(&mut self, linked: bool) -> Result<(), ClientError> {
        let Some(attempt) = self.directory.linking.attempt.clone() else {
            return Ok(());
        };
        if let Some(other) = attempt.other() {
            if linked {
                self.greet_linked_devices(other, &attempt.side)?;
            } else {
                self.drop_link_chat(&member(other)?)?;
            }
        }
        self.forget_own_contacts()?;
        self.directory.linking.attempt = None;
        self.save()?;
        self.listen_for_link();
        Ok(())
    }

    /// The core drops every note about linking but those of the device that this
    /// one is being linked with.
    fn listen_for_link(&mut self) {
        let from = match &self.directory.linking.attempt {
            None => LinkNotesFrom::Nobody,
            Some(attempt) => match attempt.other().map(member) {
                None => LinkNotesFrom::Anyone,
                Some(Ok(device)) => LinkNotesFrom::Device(device),
                Some(Err(_)) => LinkNotesFrom::Nobody,
            },
        };
        self.core.read_link_notes(from);
    }

    fn linker(&self) -> Option<&Linker> {
        match &self.directory.linking.attempt.as_ref()?.side {
            Side::New(offer) => offer.linker.as_ref(),
            Side::Existing(_) => None,
        }
    }

    fn devices<'a>(&self, linker: &'a MemberId, new: &'a MemberId) -> Devices<'a> {
        Devices {
            purpose: &LINKING,
            committer: linker,
            other: new,
        }
    }

    /// One note of each `kind` for an attempt, however often it is sent.
    fn note_id(&self, kind: &str) -> Result<String, ClientError> {
        let attempt = self.directory.linking.attempt.as_ref().ok_or(NO_LINK)?;
        Ok(derived_uuid(
            format!("link-note:{}:{kind}", attempt.id).as_bytes(),
        ))
    }

    fn tell_linking(
        &mut self,
        device: &MemberId,
        kind: &str,
        note: Note,
    ) -> Result<(), ClientError> {
        let id = self.note_id(kind)?;
        self.execute(ClientCommand::tell_linking_device(
            format!("link-note:{id}"),
            id,
            *device,
            note,
        )?)
    }
}

fn key(device: &MemberId) -> String {
    hex::encode(device.as_bytes())
}

fn member(device: &str) -> Result<MemberId, ClientError> {
    Ok(MemberId::from_bytes(
        &hex::decode(device).unwrap_or_default(),
    )?)
}

// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Linking devices with no directory (ADR 0023). One device shows a QR code and
//! the other scans it. The user types a code from the one that scanned into the
//! one that was scanned, and then confirms on the one they had.

mod codes;
mod contacts;
mod devices;
mod groups;
mod handshake;
mod locked;
mod notice;
mod offer;
mod other_way;
mod state;

use pigeon_core::{
    ClientCommand, ContactCard, LinkNotesFrom, MemberId, Signature,
    wire_proto::link_note::Body as Note,
};

pub use self::devices::{LinkedDevice, Unlinked};
pub(crate) use self::groups::Sync;
pub(crate) use self::locked::HeldNote;
use self::locked::unless_locked;
use self::offer::ShownBy;
pub(crate) use self::state::Linking;
use self::state::{Attempt, Linker, Offer, Side};
use super::device_code::nonce;
use super::{Client, ClientError, derived_uuid, new_uuid, now_ms};

/// How long the QR code is good for, and the steps after the scan.
const LIFETIME_MS: i64 = 5 * 60 * 1000;
const MAX_WRONG_CODES: u32 = 3;
const NO_LINK: ClientError = ClientError::NotAllowed("no device is being linked");

/// What a device shows as a QR code.
#[derive(Clone, PartialEq, Eq)]
pub struct LinkOffer {
    /// Whoever sees it can try to link with this device, so a host shows it on the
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
    /// On the device that scanned: show this code, and ask the user to type it
    /// on the other one.
    ShowCode(String),
    /// On the device that showed the QR code: ask for the code, for
    /// [`Client::enter_link_code`].
    EnterCode,
    /// On the device the user had: ask whether to link the other one, for
    /// [`Client::confirm_link`].
    Confirm,
    /// On the new device: the other one asks its user to confirm. On the device
    /// the user had: the new one is linked, and no relay has the notice that tells
    /// it so yet. The app has to stay open until then.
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
        let text = offer::encode(ShownBy::New, &secret, &self.card()?);
        let offer = Offer {
            secret,
            scanned: None,
            linker: None,
        };
        let expires_at_ms = self.start_attempt(Side::New(Box::new(offer)))?;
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
        let (secret, card) = offer::decode(ShownBy::New, scanned)?;
        self.check_new_device(&card)?;
        self.cancel_link()?;
        let scan = self.new_scan(&card, None)?;
        self.start_attempt(Side::Existing(Box::new(scan)))?;
        let greeted = self
            .open_link_chat(&card)
            .and_then(|()| self.say_link_hello(&card.member_id, &secret));
        if greeted.is_err() {
            self.end_attempt(false)?;
        }
        greeted
    }

    /// The user confirmed that `device`, which [`Client::pending_link`] named,
    /// is theirs. It becomes one of their devices, and the client tells the
    /// others and every contact. A host asks for the passcode or biometrics
    /// first. Fails before the code was typed.
    pub fn confirm_link(&mut self, device: &MemberId) -> Result<(), ClientError> {
        self.drop_expired_link()?;
        let scan = match &self.directory.linking.attempt {
            Some(Attempt {
                side: Side::Existing(scan),
                ..
            }) if scan.device == key(device) => scan.clone(),
            _ => return Err(NO_LINK),
        };
        let consent = scan
            .consent
            .as_ref()
            .filter(|_| scan.typing.as_ref().is_none_or(|typing| typing.is_right));
        let consent = consent.ok_or(ClientError::NotAllowed(
            "the code was not typed, or the new device did not answer yet",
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
            return self.untold_link();
        };
        let (name, step) = match &attempt.side {
            Side::Waiting(_) => (String::new(), LinkStep::Connecting),
            Side::New(offer) => self.step_of_new(offer)?,
            Side::Existing(scan) => (scan.name.clone(), self.step_of(scan)?),
        };
        Ok(Some(PendingLink {
            device: attempt.other().map(member).transpose()?,
            name,
            step,
            expires_at_ms: attempt.expires_at_ms,
        }))
    }

    /// Ends the link that is under way, on either device, and tells the other
    /// one. A device that is linked already stays linked, and is still told so, but
    /// [`Client::pending_link`] names it no longer. Does nothing when there is no
    /// link.
    pub fn cancel_link(&mut self) -> Result<(), ClientError> {
        let Some(attempt) = &self.directory.linking.attempt else {
            if self.directory.linking.notices.hide() {
                self.save()?;
            }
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
        self.directory.linking.notices.hide();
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
                self.keep_notice(&attempt)?;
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
            Side::Waiting(_) | Side::Existing(_) => None,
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

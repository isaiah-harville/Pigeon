// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! The code that the device that scanned shows, and the other one asks for.

use pigeon_core::{
    ClientCommand, MemberId, PersonId,
    wire_proto::{self as proto, link_note::Body as Note},
};

use super::state::{Linker, Offer, Scan, Side};
use super::{LinkStep, MAX_WRONG_CODES, NO_LINK, member};
use crate::client::device_code::{self, Devices, LINKING};
use crate::client::{Client, ClientError};

const NO_CODE: ClientError =
    ClientError::NotAllowed("no code is asked for now; see `pending_link`");

impl Client {
    /// Takes the code that the other device shows, on the one whose QR code was
    /// scanned. After three wrong ones the link is over. With the right one a new
    /// device agrees to be one of that person's, and never joins another person
    /// after that.
    pub fn enter_link_code(&mut self, code: &str) -> Result<(), ClientError> {
        self.drop_expired_link()?;
        match self.directory.linking.attempt.as_ref().map(|now| &now.side) {
            Some(Side::New(offer)) if offer.scanned.is_none() => {
                let linker = offer.linker.clone().filter(|linker| !linker.agreed);
                let linker = linker.ok_or(NO_CODE)?;
                if !device_code::is_same(&self.code_of_new(&linker)?.ok_or(NO_CODE)?, code) {
                    return self.count_wrong_code();
                }
                self.agree_to_link(&linker)
            }
            Some(Side::Existing(scan))
                if scan.typing.as_ref().is_some_and(|typing| !typing.is_right) =>
            {
                if !device_code::is_same(&self.code_of(scan)?.ok_or(NO_CODE)?, code) {
                    return self.count_wrong_code();
                }
                let device = member(&scan.device)?;
                self.tell_linking(&device, "typed", Note::Typed(proto::LinkCodeTyped {}))?;
                self.step_attempt(|side| {
                    if let Side::Existing(scan) = side {
                        scan.typing
                            .iter_mut()
                            .for_each(|typing| typing.is_right = true);
                    }
                })
            }
            _ => Err(NO_CODE),
        }
    }

    /// The code was typed, here or on the device that this one scanned.
    pub(super) fn agree_to_link(&mut self, linker: &Linker) -> Result<(), ClientError> {
        let id = self.note_id("consent")?;
        self.execute(ClientCommand::consent_to_link(
            format!("consent-to-link:{id}"),
            id,
            member(&linker.device)?,
            member(&linker.first)?,
        )?)?;
        self.step_attempt(|side| {
            if let Side::New(offer) = side {
                offer
                    .linker
                    .iter_mut()
                    .for_each(|linker| linker.agreed = true);
            }
        })
    }

    fn count_wrong_code(&mut self) -> Result<(), ClientError> {
        let attempt = self.directory.linking.attempt.as_mut().ok_or(NO_LINK)?;
        let wrong_codes = match &mut attempt.side {
            Side::New(offer) => offer.linker.as_mut().map(|linker| &mut linker.wrong_codes),
            Side::Existing(scan) => scan.typing.as_mut().map(|typing| &mut typing.wrong_codes),
            Side::Waiting(_) => None,
        }
        .ok_or(NO_LINK)?;
        *wrong_codes += 1;
        if *wrong_codes < MAX_WRONG_CODES {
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

    pub(super) fn step_of_new(&self, offer: &Offer) -> Result<(String, LinkStep), ClientError> {
        let Some(linker) = &offer.linker else {
            let scanned = offer.scanned.as_ref();
            let name = scanned.map_or(String::new(), |scanned| scanned.name.clone());
            return Ok((name, LinkStep::Connecting));
        };
        let step = match self.code_of_new(linker)? {
            None => LinkStep::Connecting,
            Some(_) if linker.agreed => LinkStep::Finishing,
            Some(code) if offer.scanned.is_some() => LinkStep::ShowCode(code),
            Some(_) => LinkStep::EnterCode,
        };
        Ok((linker.name.clone(), step))
    }

    pub(super) fn step_of(&self, scan: &Scan) -> Result<LinkStep, ClientError> {
        let Some(code) = self.code_of(scan)? else {
            return Ok(LinkStep::Connecting);
        };
        Ok(match (&scan.typing, &scan.consent) {
            (Some(typing), _) if !typing.is_right => LinkStep::EnterCode,
            (_, Some(_)) => LinkStep::Confirm,
            (Some(_), None) => LinkStep::Connecting,
            (None, None) => LinkStep::ShowCode(code),
        })
    }

    /// The code on the device the user had, once the new one sent its nonce.
    fn code_of(&self, scan: &Scan) -> Result<Option<String>, ClientError> {
        let (device, first) = (member(&scan.device)?, member(&scan.first)?);
        Ok(scan.challenge.map(|challenge| {
            device_code::code(
                self.devices(&self.member_id(), &device),
                &PersonId::of_linked(&first),
                &scan.nonce,
                &challenge,
            )
        }))
    }

    /// The code on the new device, once the other one opened its commitment.
    fn code_of_new(&self, linker: &Linker) -> Result<Option<String>, ClientError> {
        let (device, first) = (member(&linker.device)?, member(&linker.first)?);
        Ok(linker.revealed.map(|revealed| {
            device_code::code(
                self.devices(&device, &self.member_id()),
                &PersonId::of_linked(&first),
                &revealed,
                &linker.challenge,
            )
        }))
    }

    pub(super) fn devices<'a>(&self, linker: &'a MemberId, new: &'a MemberId) -> Devices<'a> {
        Devices {
            purpose: &LINKING,
            committer: linker,
            other: new,
        }
    }
}

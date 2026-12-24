// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Linking a device and removing one (ADR 0023). The client runs the steps in
//! which the two devices and their user agree.

use std::collections::BTreeSet;

use super::linked::{LinkNotesFrom, own_links, pairwise_payload};
use super::lists::Notices;
use super::sending::queue;
use super::{contact_position, own_account};
use crate::Error;
use crate::client::ClientOutput;
use crate::client::transaction::PigeonClient;
use crate::client::transaction::pairwise::retire_contact;
use crate::directory::{
    AccountName, LinkError, LinkedDevices, NewLink, consent_transcript, link_transcript,
};
use crate::identity::{
    ContactCard, IdentityPurpose, MemberId, SecureIdentity, Signature, SigningPublicKey,
};
use crate::storage::StateStore;
use crate::wire::proto;

impl<S: StateStore, I: SecureIdentity> PigeonClient<S, I> {
    /// Whether this device may link another one, `device` if it is known.
    pub fn check_can_link(&self, device: Option<&MemberId>) -> Result<(), Error> {
        let own = own_account(&self.state)?;
        if own.is_some_and(|own| !own.is_linked()) {
            return Err(LinkError::HasDirectoryAccount.into());
        }
        let local = self.member_id()?;
        let agreed = &self.state.link_consent_first_member_id;
        match own_links(&self.state)? {
            Some(linked) if !linked.current().contains(&local) => Err(LinkError::NotCurrent.into()),
            Some(linked) => {
                if let Some(device) = device {
                    linked.check_room(device)?;
                }
                Ok(())
            }
            None if !agreed.is_empty() && agreed != local.as_bytes() => {
                Err(LinkError::OtherPerson.into())
            }
            None => Ok(()),
        }
    }

    /// Whether this device may agree to join the person whose first device is
    /// `first`, or any person when it is not known yet.
    pub fn check_can_be_linked(&self, first: Option<&MemberId>) -> Result<(), Error> {
        let own = own_account(&self.state)?;
        if own.as_ref().is_some_and(|own| !own.is_linked()) {
            return Err(LinkError::HasDirectoryAccount.into());
        }
        let local = self.member_id()?;
        if let Some(linked) = own_links(&self.state)? {
            if linked.is_removed(&local) {
                return Err(LinkError::WasRemoved.into());
            }
            if linked.current().contains(&local) {
                return Err(LinkError::OtherPerson.into());
            }
        }
        let agreed = &self.state.link_consent_first_member_id;
        let is_other = |first: &MemberId| {
            own.as_ref()
                .is_some_and(|own| *own != AccountName::linked(first))
                || !agreed.is_empty() && agreed != first.as_bytes()
        };
        match first {
            Some(first) if is_other(first) => Err(LinkError::OtherPerson.into()),
            _ => Ok(()),
        }
    }

    pub(super) fn stage_tell_linking_device(
        &self,
        tell: &proto::TellLinkingDevice,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
    ) -> Result<(), Error> {
        let member = MemberId::from_bytes(&tell.member_id)?;
        let note = tell.note.clone().ok_or(Error::MalformedBundle)?;
        self.stage_link_note(&tell.note_id, &member, note, candidate, output)?;
        if tell.ends_chat {
            let index = contact_position(candidate, &member).ok_or(Error::InvalidKey)?;
            retire_contact(candidate, index)?;
        }
        Ok(())
    }

    fn stage_link_note(
        &self,
        note_id: &str,
        member: &MemberId,
        note: proto::LinkNote,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
    ) -> Result<(), Error> {
        let index = contact_position(candidate, member).ok_or(Error::InvalidKey)?;
        let payload = pairwise_payload(proto::pairwise_payload::Body::LinkNote(note));
        let items = self.stage_pairwise_payload(note_id, index, payload, candidate)?;
        queue(output, items);
        Ok(())
    }

    /// The person this agrees to is stored with the signature, so that no
    /// other person ever gets one from this device.
    pub(super) fn stage_consent_to_link(
        &self,
        consent: &proto::ConsentToLink,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
    ) -> Result<(), Error> {
        let first = MemberId::from_bytes(&consent.first_member_id)?;
        let linked_by = MemberId::from_bytes(&consent.member_id)?;
        self.check_can_be_linked(Some(&first))?;
        let transcript = consent_transcript(&first, &linked_by, &self.member_id()?);
        let signature = self.identity.sign(IdentityPurpose::Root, &transcript)?;
        candidate.link_consent_first_member_id = first.as_bytes().to_vec();
        candidate.link_consent_linked_by = linked_by.as_bytes().to_vec();
        let note = proto::LinkNote {
            body: Some(proto::link_note::Body::Consent(signature.to_vec())),
        };
        self.stage_link_note(&consent.note_id, &linked_by, note, candidate, output)
    }

    /// The root key of the new device comes from its chat, where it proved it.
    pub(super) fn stage_link_device(
        &self,
        link: &proto::LinkDevice,
        candidate: &mut proto::ClientCheckpoint,
        notices: &mut Notices,
    ) -> Result<(), Error> {
        let card = ContactCard::decode(&link.contact_card)?;
        let own_card = ContactCard::decode(&link.own_contact_card)?;
        let (device, local) = (card.member_id(), self.member_id()?);
        self.check_can_link(Some(&device))?;
        if own_card.member_id() != local {
            return Err(Error::InvalidSignature);
        }
        let index = contact_position(candidate, &device).ok_or(Error::InvalidKey)?;
        let device_key =
            SigningPublicKey::from_bytes(&candidate.pairwise_contacts[index].identity)?;
        let linked = match own_links(candidate)? {
            Some(linked) => linked,
            None => {
                let own_key = self.identity.ensure_public_key(IdentityPurpose::Root)?;
                let alone = LinkedDevices::first(own_key, own_card);
                candidate.own_account = Some(alone.account().to_proto());
                self.stage_store_links(alone.clone(), None, candidate, notices)?;
                alone
            }
        };
        let transcript = link_transcript(&linked.first_device(), &local, &device);
        let next = linked.with_link(NewLink {
            device_key,
            card,
            linked_by: local,
            by_linker: self.identity.sign(IdentityPurpose::Root, &transcript)?,
            by_device: Signature::from_bytes(&link.consent_signature)?,
        })?;
        candidate.pairwise_contacts[index].relationship =
            proto::PairwiseRelationship::Contact as i32;
        self.stage_store_links(next, None, candidate, notices)
    }

    /// Tells each device that goes before it drops the chat with it. The others
    /// and the contacts hear from the follow-up.
    pub(super) fn stage_unlink_device(
        &self,
        command_id: &str,
        unlink: &proto::UnlinkDevice,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
        notices: &mut Notices,
    ) -> Result<(), Error> {
        let linked = own_links(candidate)?.ok_or(LinkError::NotLinked)?;
        let device = MemberId::from_bytes(&unlink.member_id)?;
        let keep = unlink
            .kept_member_ids
            .iter()
            .map(|kept| MemberId::from_bytes(kept))
            .collect::<Result<BTreeSet<_>, _>>()?;
        let (next, gone) = linked.without(&device, &keep, &self.member_id()?)?;
        let said = self.sign_links(&next)?;
        for device in &gone {
            if let Some(index) = contact_position(candidate, device)
                && !candidate.pairwise_contacts[index].group_id.is_empty()
            {
                self.stage_tell_links_to(index, command_id, &said, candidate, output)?;
            }
        }
        self.stage_store_links(next, None, candidate, notices)
    }

    /// Returns whether the card is another one than before.
    pub(super) fn stage_set_linked_card(
        &self,
        set: &proto::SetLinkedCard,
        candidate: &mut proto::ClientCheckpoint,
        notices: &mut Notices,
    ) -> Result<bool, Error> {
        let card = ContactCard::decode(&set.contact_card)?;
        if card.member_id() != self.member_id()? {
            return Err(Error::InvalidSignature);
        }
        let Some(linked) = own_links(candidate)? else {
            return Ok(false);
        };
        let next = linked.with_card(card);
        if next == linked {
            return Ok(false);
        }
        self.stage_store_links(next, None, candidate, notices)?;
        Ok(true)
    }

    pub(in crate::client::transaction) fn stage_receive_link_note(
        &self,
        member: &MemberId,
        note: &proto::LinkNote,
        notices: &mut Notices,
    ) {
        let is_wanted = match self.link_notes_from {
            LinkNotesFrom::Nobody => false,
            LinkNotesFrom::Anyone => true,
            LinkNotesFrom::Device(device) => device == *member,
        };
        if is_wanted {
            notices.push(
                "link-note",
                proto::app_event::Body::LinkNoteReceived(proto::LinkNoteReceived {
                    sender_member_id: member.as_bytes().to_vec(),
                    note: Some(note.clone()),
                }),
            );
        }
    }
}

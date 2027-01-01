// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Telling the user's contacts and other devices what this one knows of its
//! person's linked devices.

use prost::Message;

use super::contact_position;
use super::linked::{own_links, pairwise_payload};
use super::sending::queue;
use crate::Error;
use crate::client::ClientOutput;
use crate::client::transaction::PigeonClient;
use crate::directory::{LinkedDevices, SpokenDevices, spoken_transcript};
use crate::identity::{IdentityPurpose, MemberId, SecureIdentity, Signature};
use crate::storage::StateStore;
use crate::wire::{MAX_PENDING_EFFECT_BYTES, MAX_PENDING_OUTBOUND_ENTRIES, proto};

const CONTACT: i32 = proto::PairwiseRelationship::Contact as i32;

impl<S: StateStore, I: SecureIdentity> PigeonClient<S, I> {
    /// Tells each contact and own device what this one knows of its person's
    /// devices, as fast as the queue empties. Own devices come first, because one
    /// that was just linked waits to hear it. A device that was removed tells
    /// too: it is true, and some may not have heard.
    pub(in crate::client::transaction) fn stage_tell_links(
        &self,
        command_id: &str,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
    ) -> Result<(), Error> {
        let Some(linked) = own_links(candidate)?.filter(|_| self.reads_links) else {
            return Ok(());
        };
        self.stage_meet_own_devices(&linked, candidate, output)?;
        let digest = linked.digest_with_cards();
        let mut signed = None;
        for index in self.own_devices_first(candidate)? {
            let contact = &candidate.pairwise_contacts[index];
            if contact.relationship != CONTACT
                || contact.group_id.is_empty()
                || contact.told_own_list == digest
            {
                continue;
            }
            if !has_room(candidate, output) {
                return Ok(());
            }
            let said = match &signed {
                Some(said) => said,
                None => signed.insert(self.sign_links(&linked)?),
            };
            self.stage_tell_links_to(index, command_id, said, candidate, output)?;
            candidate.pairwise_contacts[index].told_own_list = digest.to_vec();
        }
        Ok(())
    }

    fn own_devices_first(&self, candidate: &proto::ClientCheckpoint) -> Result<Vec<usize>, Error> {
        let own = self.own_devices(candidate)?;
        let contacts = &candidate.pairwise_contacts;
        let mut order: Vec<_> = (0..contacts.len()).collect();
        order.sort_by_key(|index| {
            !own.iter()
                .any(|device| contacts[*index].member_id == device.as_bytes())
        });
        Ok(order)
    }

    /// Opens a chat with each own device another one linked, so that every
    /// device can tell every other whom it removes.
    fn stage_meet_own_devices(
        &self,
        linked: &LinkedDevices,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
    ) -> Result<(), Error> {
        let own_relays = linked.relays_of(&self.member_id()?);
        for device in self.own_devices(candidate)? {
            if contact_position(candidate, &device).is_none() {
                let person = linked.account().digest();
                self.stage_open_for_group(person, &own_relays, &device, candidate, output)?;
            }
        }
        Ok(())
    }

    pub(super) fn stage_tell_links_to(
        &self,
        index: usize,
        command_id: &str,
        said: &proto::SignedLinkedDevices,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
    ) -> Result<(), Error> {
        let payload = pairwise_payload(proto::pairwise_payload::Body::LinkedDevices(said.clone()));
        let id = format!("{command_id}:links:{index}");
        let items = self.stage_pairwise_payload(&id, index, payload, candidate)?;
        queue(output, items);
        Ok(())
    }

    /// `linked` with contact cards, as this device says it.
    pub(super) fn sign_links(
        &self,
        linked: &LinkedDevices,
    ) -> Result<proto::SignedLinkedDevices, Error> {
        let (local, signature) = self.sign_word(linked)?;
        Ok(proto::SignedLinkedDevices {
            devices: Some(linked.to_proto()),
            said_by: local.as_bytes().to_vec(),
            signature: signature.to_vec(),
        })
    }

    /// The same without contact cards, for a group.
    pub(in crate::client::transaction) fn speak(
        &self,
        linked: &LinkedDevices,
    ) -> Result<SpokenDevices, Error> {
        let (local, signature) = self.sign_word(linked)?;
        Ok(SpokenDevices::signed(linked, local, signature))
    }

    fn sign_word(&self, linked: &LinkedDevices) -> Result<(MemberId, Signature), Error> {
        let local = self.member_id()?;
        let transcript = spoken_transcript(&local, &linked.digest());
        let signature = self.identity.sign(IdentityPurpose::Root, &transcript)?;
        Ok((local, signature))
    }
}

/// Statements leave half of what all chats share to the user's messages.
fn has_room(candidate: &proto::ClientCheckpoint, output: &ClientOutput) -> bool {
    let staged = output.outbound.iter().map(|item| &item.inner);
    let (mut count, mut bytes) = (0, 0);
    for item in candidate.pending_outbound.iter().chain(staged) {
        count += 1;
        bytes += item.encoded_len();
    }
    count < MAX_PENDING_OUTBOUND_ENTRIES / 2 && bytes < MAX_PENDING_EFFECT_BYTES / 2
}

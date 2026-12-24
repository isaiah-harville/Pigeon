// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Devices that vouch for each other, for a person whom no directory lists
//! (ADR 0023).
//!
//! What a client knows of them is a set of links and a set of removals. Links
//! are only added, and a removal only gets stricter. So two clients that know
//! the same agree, in whatever order they heard it, and nothing old brings a
//! removed device back.

mod bare;
mod graph;
mod spoken;
#[cfg(test)]
mod tests;
mod wire;

use core::fmt;
use std::collections::{BTreeMap, BTreeSet};

use sha2::{Digest, Sha256};

use super::list::HeldList;
use super::{AccountName, DirectoryError};
use crate::Error;
use crate::identity::{ContactCard, MemberId, Signature, SigningPublicKey};
pub(crate) use bare::person_named_by;
pub(crate) use graph::DeviceGraph;
use graph::Edge;
pub use spoken::SpokenDevices;
pub(crate) use spoken::{Word, remember_spoken, remember_spoken_in_group, spoken_transcript};

pub(crate) use wire::{consent_transcript, link_transcript};

/// The directory name of every linked person. No host can pin it.
pub(crate) const LINKED_DIRECTORY: &str = "linked-devices.pigeon";

const MAX_LINKED_DEVICES: usize = 8;
const MAX_LINKS_WHEN_LINKING: usize = 12;
const MAX_REMOVED_WHEN_LINKING: usize = 256;
/// Room past those for devices that each link one at the same time.
const MAX_HELD_DEVICES: usize = 12;
const MAX_HELD_LINKS: usize = 16;
const MAX_HELD_REMOVED: usize = 400;
/// The devices held when that many are removed can still be removed.
pub(crate) const MAX_REMOVED: usize = MAX_HELD_REMOVED + MAX_HELD_LINKS + 1;

/// Why a device could not be linked or removed, or what a device said about
/// its person's devices was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkError {
    Malformed(&'static str),
    /// A device named in a link did not sign it.
    BadSignature,
    /// The device is not one of the person's now.
    NotCurrent,
    /// The person has as many devices as one may have.
    TooManyDevices,
    /// Too many devices were linked or removed over time.
    TooManyChanges,
    /// The device was removed once. Its key never comes back.
    WasRemoved,
    /// This device belongs to an account of a directory.
    HasDirectoryAccount,
    /// This device is not linked to any other.
    NotLinked,
    /// This device agreed to join another person, or is one already.
    OtherPerson,
    /// A device of a linked person is removed, not rejected.
    UseUnlink,
}

impl fmt::Display for LinkError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Malformed(why) => return write!(f, "invalid linked devices: {why}"),
            Self::BadSignature => "a device named in this link did not sign it",
            Self::NotCurrent => "this device is not one of the person's linked devices",
            Self::TooManyDevices => "a person can link at most 8 devices; remove one first",
            Self::TooManyChanges => {
                "too many devices were linked and removed; start with a new identity"
            }
            Self::WasRemoved => {
                "this device was removed; create a new identity on it, then link it again"
            }
            Self::HasDirectoryAccount => {
                "this device belongs to an account, whose directory lists its devices"
            }
            Self::NotLinked => "this device is not linked to another one",
            Self::UseUnlink => "these devices were linked; remove one with unlink_device",
            Self::OtherPerson => {
                "this device belongs to another person's linked devices; create a new identity \
                 on it to link it here"
            }
        })
    }
}

impl From<LinkError> for Error {
    fn from(error: LinkError) -> Self {
        DirectoryError::Link(error).into()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Link {
    device_key: SigningPublicKey,
    by_linker: Signature,
    by_device: Signature,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct LinkedDevices {
    first_key: SigningPublicKey,
    graph: DeviceGraph<Link>,
    cards: BTreeMap<MemberId, ContactCard>,
}

/// A device to add, with what both ends signed.
pub(crate) struct NewLink {
    pub(crate) device_key: SigningPublicKey,
    pub(crate) card: ContactCard,
    pub(crate) linked_by: MemberId,
    pub(crate) by_linker: Signature,
    pub(crate) by_device: Signature,
}

impl LinkedDevices {
    pub(crate) fn shape(&self) -> DeviceGraph<()> {
        self.graph.shape()
    }

    /// A person who is one device so far.
    pub(crate) fn first(key: SigningPublicKey, card: ContactCard) -> Self {
        let first = MemberId::of(&key);
        Self {
            first_key: key,
            graph: DeviceGraph::first(first),
            cards: BTreeMap::from([(first, card)]),
        }
    }

    /// What this client knows, as `by` would say it.
    pub(crate) fn word_of(&self, by: MemberId) -> Word {
        Word {
            by,
            devices: self.graph.shape(),
        }
    }

    pub(crate) fn first_device(&self) -> MemberId {
        self.graph.first_device()
    }

    pub(crate) fn account(&self) -> AccountName {
        AccountName::linked(&self.first_device())
    }

    /// The person's devices now.
    pub(crate) fn current(&self) -> BTreeSet<MemberId> {
        self.graph.current()
    }

    /// Every device named, now or once one of the person's.
    pub(crate) fn named(&self) -> BTreeSet<MemberId> {
        self.graph.named()
    }

    pub(crate) fn is_removed(&self, device: &MemberId) -> bool {
        self.graph.is_removed(device)
    }

    pub(crate) fn linked_by(&self, device: &MemberId) -> Option<MemberId> {
        self.graph.linked_by(device)
    }

    fn pruned(mut self) -> Self {
        self.graph = self.graph.pruned();
        let current = self.current();
        self.cards.retain(|device, _| current.contains(device));
        self
    }

    pub(crate) fn heard_first(mut self) -> Self {
        self.graph = self.graph.heard_first();
        self
    }

    /// Whether both could be true of one person now: a device that `said` counts
    /// is one here too. If not, each side removed all that the other has.
    pub(crate) fn agrees_with(&self, said: &Self) -> bool {
        said.current()
            .iter()
            .any(|device| self.takes_word_of(device, said))
    }

    pub(crate) fn takes_word_of(&self, device: &MemberId, said: &Self) -> bool {
        self.graph.takes_word_of(device, &said.graph)
    }

    /// What this client knows after `by`, which may say so, said `said`. A
    /// device's own card replaces the one held.
    pub(crate) fn merged(&self, said: &Self, by: &MemberId) -> Self {
        let mut next = self.clone();
        for (device, card) in &said.cards {
            if device == by {
                next.cards.insert(*device, card.clone());
            } else {
                next.cards.entry(*device).or_insert_with(|| card.clone());
            }
        }
        next.graph = self.graph.merged(&said.graph);
        next.pruned()
    }

    pub(crate) fn check_room(&self, device: &MemberId) -> Result<(), LinkError> {
        self.graph.check_room(device)
    }

    pub(crate) fn with_link(&self, new: NewLink) -> Result<Self, LinkError> {
        let device = MemberId::of(&new.device_key);
        self.check_room(&device)?;
        if !self.current().contains(&new.linked_by) {
            return Err(LinkError::NotCurrent);
        }
        let mut next = self.clone();
        next.graph.links.insert(
            Edge {
                device,
                linked_by: new.linked_by,
            },
            Link {
                device_key: new.device_key,
                by_linker: new.by_linker,
                by_device: new.by_device,
            },
        );
        next.cards.insert(device, new.card);
        next.check_signatures()?;
        Ok(next.pruned())
    }

    /// Removes `device` and the devices that hang from it, but for those in
    /// `keep` and the way to `by`, who says so. Returns those that go.
    pub(crate) fn without(
        &self,
        device: &MemberId,
        keep: &BTreeSet<MemberId>,
        by: &MemberId,
    ) -> Result<(Self, BTreeSet<MemberId>), LinkError> {
        let mut next = self.clone();
        let (graph, gone) = self.graph.without(device, keep, by)?;
        next.graph = graph;
        Ok((next.pruned(), gone))
    }

    pub(crate) fn with_card(&self, card: ContactCard) -> Self {
        let mut next = self.clone();
        next.cards.insert(card.member_id(), card);
        next.pruned()
    }

    pub(crate) fn relays_of(&self, device: &MemberId) -> Vec<String> {
        let card = self.cards.get(device);
        card.map_or_else(Vec::new, |card| card.relay_urls().to_vec())
    }

    pub(crate) fn digest(&self) -> [u8; 32] {
        self.graph.digest()
    }

    /// Changes with the cards too, so each contact is told of a new one.
    pub(crate) fn digest_with_cards(&self) -> [u8; 32] {
        let mut hash = Sha256::new();
        hash.update(self.digest());
        for card in self.cards.values() {
            let card = card.encode();
            hash.update((card.len() as u32).to_be_bytes());
            hash.update(card);
        }
        hash.finalize().into()
    }

    /// The current devices as a list, which 1:1 chats and notices follow as they
    /// do a directory's. `version` is this client's own count.
    pub(crate) fn as_list(&self, version: u64, left_out: &BTreeSet<MemberId>) -> HeldList {
        let cards = self
            .cards
            .iter()
            .filter(|(device, _)| !left_out.contains(device))
            .map(|(_, card)| card.clone());
        HeldList::linked(self.account(), version, self.digest(), cards)
    }
}

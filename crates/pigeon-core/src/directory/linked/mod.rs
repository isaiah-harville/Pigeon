// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Devices that vouch for each other, for a person whom no directory lists
//! (ADR 0023).
//!
//! What a client knows of them is a set of links and a set of removals. Links
//! are only added, and a removal only gets stricter. So two clients that know
//! the same agree, in whatever order they heard it, and nothing old brings a
//! removed device back.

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
const MAX_REMOVED: usize = MAX_HELD_REMOVED + MAX_HELD_LINKS + 1;

const LINKED_DIGEST_DOMAIN: &[u8] = b"pigeon.linked-devices.v1";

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

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Edge {
    device: MemberId,
    linked_by: MemberId,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct LinkedDevices {
    first_key: SigningPublicKey,
    first: MemberId,
    links: BTreeMap<Edge, Link>,
    /// Each removed device, and those whose link by it still stands.
    removed: BTreeMap<MemberId, BTreeSet<MemberId>>,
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
    /// A person who is one device so far.
    pub(crate) fn first(key: SigningPublicKey, card: ContactCard) -> Self {
        let first = MemberId::of(&key);
        Self {
            first_key: key,
            first,
            links: BTreeMap::new(),
            removed: BTreeMap::new(),
            cards: BTreeMap::from([(first, card)]),
        }
    }

    pub(crate) fn first_device(&self) -> MemberId {
        self.first
    }

    pub(crate) fn account(&self) -> AccountName {
        AccountName::linked(&self.first)
    }

    /// The person's devices now.
    pub(crate) fn current(&self) -> BTreeSet<MemberId> {
        self.reached()
            .into_keys()
            .filter(|device| !self.is_removed(device))
            .collect()
    }

    /// Every device named, now or once one of the person's.
    pub(crate) fn named(&self) -> BTreeSet<MemberId> {
        self.links
            .keys()
            .map(|edge| edge.device)
            .chain(self.removed.keys().copied())
            .chain([self.first])
            .collect()
    }

    pub(crate) fn is_removed(&self, device: &MemberId) -> bool {
        self.removed.contains_key(device)
    }

    pub(crate) fn linked_by(&self, device: &MemberId) -> Option<MemberId> {
        self.reached().remove(device).flatten()
    }

    /// The devices whose links stand, and which device linked each. The first
    /// device is linked by none. Of several links to a device the shortest way
    /// from the first device counts, then the lowest member id.
    fn reached(&self) -> BTreeMap<MemberId, Option<MemberId>> {
        let mut reached = BTreeMap::from([(self.first, None)]);
        loop {
            let next: BTreeMap<_, _> = self
                .links
                .keys()
                .rev()
                .filter(|edge| {
                    !reached.contains_key(&edge.device)
                        && reached.contains_key(&edge.linked_by)
                        && self.stands(edge)
                })
                .map(|edge| (edge.device, Some(edge.linked_by)))
                .collect();
            if next.is_empty() {
                return reached;
            }
            reached.extend(next);
        }
    }

    /// A link does not say when it was signed. So one by a removed device
    /// counts only if every device that removed it knew of the link and kept it.
    fn stands(&self, edge: &Edge) -> bool {
        self.removed
            .get(&edge.linked_by)
            .is_none_or(|kept| kept.contains(&edge.device))
    }

    /// Drops the links no current device needs, and what is kept of others.
    fn pruned(mut self) -> Self {
        let reached = self.reached();
        let current = self.current();
        let mut needed = BTreeSet::new();
        for device in &current {
            let mut device = *device;
            while let Some(Some(linked_by)) = reached.get(&device) {
                needed.insert(Edge {
                    device,
                    linked_by: *linked_by,
                });
                device = *linked_by;
            }
        }
        self.links.retain(|edge, _| needed.contains(edge));
        for (linked_by, kept) in &mut self.removed {
            kept.retain(|device| {
                needed.contains(&Edge {
                    device: *device,
                    linked_by: *linked_by,
                })
            });
        }
        self.cards.retain(|device, _| current.contains(device));
        self
    }

    /// What a client starts with when it hears of a person first. Of too many
    /// removals only those that matter to a link are sure to stay.
    pub(crate) fn heard_first(mut self) -> Self {
        let (mut kept, others): (BTreeMap<_, _>, BTreeMap<_, _>) =
            std::mem::take(&mut self.removed)
                .into_iter()
                .partition(|(device, _)| {
                    *device == self.first || self.links.keys().any(|edge| edge.device == *device)
                });
        let room = MAX_HELD_REMOVED.saturating_sub(kept.len());
        kept.extend(others.into_iter().take(room));
        self.removed = kept;
        self
    }

    /// Whether both could be true of one person now: a device that `said` counts
    /// is one here too. If not, each side removed all that the other has.
    pub(crate) fn agrees_with(&self, said: &Self) -> bool {
        said.current()
            .iter()
            .any(|device| self.takes_word_of(device, said))
    }

    /// Whether `device` may say who this person's devices are: it is one now, or
    /// links in `said` lead to it from what is held here.
    pub(crate) fn takes_word_of(&self, device: &MemberId, said: &Self) -> bool {
        let mut known = self.clone();
        known.links.extend(said.links.clone());
        self.first == said.first && known.current().contains(device)
    }

    /// What this client knows after `by`, which may say so, said `said`. A
    /// device's own card replaces the one held. When both know of more links
    /// than one may hold, the removals count and the links held stay. A person
    /// with too many removals gets no new link, so that none is forgotten.
    pub(crate) fn merged(&self, said: &Self, by: &MemberId) -> Self {
        let mut held = self.clone();
        let known = held.named();
        for (device, kept) in &said.removed {
            if let Some(held_kept) = held.removed.get_mut(device) {
                held_kept.retain(|device| kept.contains(device));
            } else if known.contains(device) || held.removed.len() < MAX_HELD_REMOVED {
                held.removed.insert(*device, kept.clone());
            }
        }
        for (device, card) in &said.cards {
            if device == by {
                held.cards.insert(*device, card.clone());
            } else {
                held.cards.entry(*device).or_insert_with(|| card.clone());
            }
        }
        let mut both = held.clone();
        both.links.extend(said.links.clone());
        let both = both.pruned();
        if both.removed.len() < MAX_HELD_REMOVED
            && both.links.len() <= MAX_HELD_LINKS
            && both.current().len() <= MAX_HELD_DEVICES
        {
            both
        } else {
            held.pruned()
        }
    }

    /// Whether `device` can be linked, before anyone is asked to agree.
    pub(crate) fn check_room(&self, device: &MemberId) -> Result<(), LinkError> {
        if self.is_removed(device) {
            return Err(LinkError::WasRemoved);
        }
        let current = self.current();
        if !current.contains(device) && current.len() >= MAX_LINKED_DEVICES {
            return Err(LinkError::TooManyDevices);
        }
        if self.links.len() >= MAX_LINKS_WHEN_LINKING
            || self.removed.len() >= MAX_REMOVED_WHEN_LINKING
        {
            return Err(LinkError::TooManyChanges);
        }
        Ok(())
    }

    pub(crate) fn with_link(&self, new: NewLink) -> Result<Self, LinkError> {
        let device = MemberId::of(&new.device_key);
        self.check_room(&device)?;
        if !self.current().contains(&new.linked_by) {
            return Err(LinkError::NotCurrent);
        }
        let mut next = self.clone();
        next.links.insert(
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
        let current = self.current();
        if !current.contains(device) || !current.contains(by) {
            return Err(LinkError::NotCurrent);
        }
        let reached = self.reached();
        let way_from_first = |of: &MemberId| {
            let mut way = vec![*of];
            while let Some(Some(linked_by)) = way.last().and_then(|at| reached.get(at)) {
                way.push(*linked_by);
            }
            way
        };
        let own_way = way_from_first(by);
        let gone: BTreeSet<_> = current
            .iter()
            .filter(|other| {
                *other == device
                    || !keep.contains(other)
                        && !own_way.contains(other)
                        && way_from_first(other).contains(device)
            })
            .copied()
            .collect();
        let mut next = self.clone();
        for removed in &gone {
            let kept = reached
                .iter()
                .filter(|(_, linked_by)| linked_by.as_ref() == Some(removed))
                .map(|(device, _)| *device)
                .collect();
            next.removed.insert(*removed, kept);
        }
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

    /// Names what two clients know, for comparing. Cards and signatures are left
    /// out: a card follows its own device, and ML-DSA signatures of one link
    /// can differ.
    pub(crate) fn digest(&self) -> [u8; 32] {
        let mut hash = Sha256::new();
        hash.update(LINKED_DIGEST_DOMAIN);
        hash.update(self.first.as_bytes());
        hash.update((self.links.len() as u32).to_be_bytes());
        for edge in self.links.keys() {
            hash.update(edge.device.as_bytes());
            hash.update(edge.linked_by.as_bytes());
        }
        for (device, kept) in &self.removed {
            hash.update(device.as_bytes());
            hash.update((kept.len() as u32).to_be_bytes());
            for kept in kept {
                hash.update(kept.as_bytes());
            }
        }
        hash.finalize().into()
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

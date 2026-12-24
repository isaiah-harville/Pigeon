// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Which device linked which, and which were removed. A contact keeps `L`, what
//! both ends of a link signed. A group keeps nothing for it, because each member
//! checked the signatures when the link came in.

use std::collections::{BTreeMap, BTreeSet};

use sha2::{Digest, Sha256};

use super::{
    LinkError, MAX_HELD_DEVICES, MAX_HELD_LINKS, MAX_HELD_REMOVED, MAX_LINKED_DEVICES,
    MAX_LINKS_WHEN_LINKING, MAX_REMOVED_WHEN_LINKING,
};
use crate::identity::MemberId;

const LINKED_DIGEST_DOMAIN: &[u8] = b"pigeon.linked-devices.v1";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Edge {
    pub(crate) device: MemberId,
    pub(crate) linked_by: MemberId,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DeviceGraph<L> {
    pub(super) first: MemberId,
    pub(super) links: BTreeMap<Edge, L>,
    /// Each removed device, and those whose link by it still stands.
    pub(super) removed: BTreeMap<MemberId, BTreeSet<MemberId>>,
}

impl DeviceGraph<()> {
    pub(crate) fn is_pruned(&self) -> bool {
        *self == self.clone().pruned()
    }

    pub(crate) fn removals(&self) -> BTreeMap<MemberId, BTreeSet<MemberId>> {
        self.removed.clone()
    }
}

impl<L: Clone> DeviceGraph<L> {
    pub(crate) fn first(first: MemberId) -> Self {
        Self {
            first,
            links: BTreeMap::new(),
            removed: BTreeMap::new(),
        }
    }

    pub(super) fn shape(&self) -> DeviceGraph<()> {
        DeviceGraph {
            first: self.first,
            links: self.links.keys().map(|edge| (*edge, ())).collect(),
            removed: self.removed.clone(),
        }
    }

    pub(crate) fn first_device(&self) -> MemberId {
        self.first
    }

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

    /// The first device and each one with a link: what signatures show to be the
    /// person's, now or once.
    pub(crate) fn shown_devices(&self) -> impl Iterator<Item = MemberId> {
        self.links
            .keys()
            .map(|edge| edge.device)
            .chain([self.first])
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
    pub(super) fn pruned(mut self) -> Self {
        let reached = self.reached();
        let mut needed = BTreeSet::new();
        for device in self.current() {
            let mut device = device;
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

    /// Whether `device` may say who this person's devices are: it is one now, or
    /// links in `said` lead to it from what is held here.
    pub(crate) fn takes_word_of(&self, device: &MemberId, said: &Self) -> bool {
        let mut known = self.clone();
        known.links.extend(said.links.clone());
        self.first == said.first && known.current().contains(device)
    }

    /// What is known after a device that may say so said `said`. When both know
    /// of more links than one may hold, the removals count and the links held
    /// stay. A person with too many removals gets no new link, so that none is
    /// forgotten.
    pub(crate) fn merged(&self, said: &Self) -> Self {
        let mut held = self.clone();
        let known = held.named();
        for (device, kept) in &said.removed {
            if let Some(held_kept) = held.removed.get_mut(device) {
                held_kept.retain(|device| kept.contains(device));
            } else if known.contains(device) || held.removed.len() < MAX_HELD_REMOVED {
                held.removed.insert(*device, kept.clone());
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

    /// Removes `device` and the devices that hang from it, but for those in
    /// `keep` and the way to `by`, who says so. Returns those that go.
    pub(super) fn without(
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

    /// Names what two clients know, for comparing, and what a device signs.
    /// Cards and signatures are left out: a card follows its own device, and
    /// ML-DSA signatures of one link can differ.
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
}

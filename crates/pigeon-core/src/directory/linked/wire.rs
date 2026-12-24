// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! The encoding of linked devices, and the signatures that make a link.

use std::collections::{BTreeMap, BTreeSet};

use prost::Message;

use super::{DeviceGraph, Edge, Link, LinkError, LinkedDevices};
use super::{MAX_HELD_DEVICES, MAX_HELD_LINKS, MAX_REMOVED};
use crate::identity::{ContactCard, MemberId, Signature, SigningPublicKey, mailbox_address};
use crate::wire::proto;

const LINK_DOMAIN: &[u8] = b"pigeon.device-link.v1";
const CONSENT_DOMAIN: &[u8] = b"pigeon.device-link-consent.v1";

/// What `linked_by` signs to say that `device` is the same person's.
pub(crate) fn link_transcript(
    first: &MemberId,
    linked_by: &MemberId,
    device: &MemberId,
) -> Vec<u8> {
    transcript(LINK_DOMAIN, first, linked_by, device)
}

/// What `device` signs to agree.
pub(crate) fn consent_transcript(
    first: &MemberId,
    linked_by: &MemberId,
    device: &MemberId,
) -> Vec<u8> {
    transcript(CONSENT_DOMAIN, first, linked_by, device)
}

fn transcript(domain: &[u8], first: &MemberId, linked_by: &MemberId, device: &MemberId) -> Vec<u8> {
    let ids = [first, linked_by, device].map(|id| id.as_bytes().as_slice());
    [domain, ids[0], ids[1], ids[2]].concat()
}

impl LinkedDevices {
    pub(crate) fn to_proto(&self) -> proto::LinkedDevices {
        let bytes = |member: &MemberId| member.as_bytes().to_vec();
        proto::LinkedDevices {
            first_device_key: self.first_key.to_vec(),
            links: self
                .graph
                .links
                .iter()
                .map(|(edge, link)| proto::DeviceLink {
                    device_key: link.device_key.to_vec(),
                    linked_by: bytes(&edge.linked_by),
                    link_signature: link.by_linker.to_vec(),
                    consent_signature: link.by_device.to_vec(),
                })
                .collect(),
            removed: self.graph.removed_to_proto(),
            contact_cards: self.cards.values().map(ContactCard::encode).collect(),
        }
    }

    pub(crate) fn encode(&self) -> Vec<u8> {
        self.to_proto().encode_to_vec()
    }

    /// Reads what another device said, and checks every signature in it. A link
    /// that no current device needs is refused: with a link from another
    /// statement it could lead to a device whose card nobody has.
    pub(crate) fn verify(said: &proto::LinkedDevices) -> Result<Self, LinkError> {
        let read = Self::from_proto(said)?;
        read.check_pruned()?;
        read.check_signatures()?;
        Ok(read)
    }

    pub(super) fn check_pruned(&self) -> Result<(), LinkError> {
        if *self != self.clone().pruned() {
            return Err(LinkError::Malformed("a link that no device needs"));
        }
        Ok(())
    }

    /// Reads what [`Self::verify`] accepted before it was stored.
    pub(crate) fn from_stored(bytes: &[u8]) -> Result<Self, LinkError> {
        let stored = proto::LinkedDevices::decode(bytes)
            .map_err(|_| LinkError::Malformed("malformed encoding"))?;
        Self::from_proto(&stored)
    }

    pub(super) fn keys(&self) -> BTreeMap<MemberId, &SigningPublicKey> {
        self.graph
            .links
            .iter()
            .map(|(edge, link)| (edge.device, &link.device_key))
            .chain([(self.first_device(), &self.first_key)])
            .collect()
    }

    pub(super) fn check_signatures(&self) -> Result<(), LinkError> {
        let keys = self.keys();
        let first = self.first_device();
        for (edge, link) in &self.graph.links {
            let linker = keys
                .get(&edge.linked_by)
                .ok_or(LinkError::Malformed("a link by a device that has none"))?;
            let by_linker = link_transcript(&first, &edge.linked_by, &edge.device);
            let by_device = consent_transcript(&first, &edge.linked_by, &edge.device);
            linker
                .verify(&by_linker, &link.by_linker)
                .and_then(|()| link.device_key.verify(&by_device, &link.by_device))
                .map_err(|_| LinkError::BadSignature)?;
        }
        Ok(())
    }

    fn from_proto(said: &proto::LinkedDevices) -> Result<Self, LinkError> {
        let mut read = Self::read_links(said)?;
        read.cards = read.read_cards(&said.contact_cards)?;
        Ok(read)
    }

    /// Reads all but the contact cards.
    pub(super) fn read_links(said: &proto::LinkedDevices) -> Result<Self, LinkError> {
        let malformed = LinkError::Malformed;
        if said.links.len() > MAX_HELD_LINKS
            || said.removed.len() > MAX_REMOVED
            || said.contact_cards.len() > MAX_HELD_DEVICES
        {
            return Err(malformed("too many devices"));
        }
        let key = |bytes: &[u8]| {
            SigningPublicKey::from_bytes(bytes)
                .map_err(|_| malformed("a device's key is not valid"))
        };
        let signature = |bytes: &[u8]| {
            Signature::from_bytes(bytes).map_err(|_| malformed("a signature is not valid"))
        };
        let first_key = key(&said.first_device_key)?;
        let first = MemberId::of(&first_key);
        let mut links = BTreeMap::new();
        for link in &said.links {
            let device_key = key(&link.device_key)?;
            let edge = Edge {
                device: MemberId::of(&device_key),
                linked_by: member(&link.linked_by)?,
            };
            if edge.device == first || edge.device == edge.linked_by {
                return Err(malformed("a link to the device that made it, or the first"));
            }
            let link = Link {
                device_key,
                by_linker: signature(&link.link_signature)?,
                by_device: signature(&link.consent_signature)?,
            };
            in_order(&mut links, edge, link)?;
        }
        Ok(Self {
            first_key,
            graph: DeviceGraph {
                first,
                links,
                removed: read_removed(&said.removed)?,
            },
            cards: BTreeMap::new(),
        })
    }

    /// One card for each current device, which must route to that device's key.
    fn read_cards(&self, cards: &[Vec<u8>]) -> Result<BTreeMap<MemberId, ContactCard>, LinkError> {
        let malformed = LinkError::Malformed;
        let keys = self.keys();
        let current = self.current();
        let mut read = BTreeMap::new();
        for card in cards {
            let card = ContactCard::decode(card)
                .map_err(|_| malformed("a device's contact card is not valid"))?;
            let device = card.member_id();
            let is_theirs = keys
                .get(&device)
                .is_some_and(|key| mailbox_address(key) == card.mailbox_address());
            if !is_theirs || !current.contains(&device) {
                return Err(malformed("a contact card of none of the devices"));
            }
            in_order(&mut read, device, card)?;
        }
        if read.len() != current.len() {
            return Err(malformed("a device has no contact card"));
        }
        Ok(read)
    }
}

impl<L> DeviceGraph<L> {
    fn removed_to_proto(&self) -> Vec<proto::RemovedDevice> {
        let bytes = |member: &MemberId| member.as_bytes().to_vec();
        self.removed
            .iter()
            .map(|(device, kept)| proto::RemovedDevice {
                member_id: bytes(device),
                kept_member_ids: kept.iter().map(bytes).collect(),
            })
            .collect()
    }
}

/// How a group's policy holds it. Its members checked the signatures before.
impl DeviceGraph<()> {
    pub(crate) fn to_proto(&self) -> (Vec<proto::GroupDeviceLink>, Vec<proto::RemovedDevice>) {
        let links = self.links.keys().map(|edge| proto::GroupDeviceLink {
            member_id: edge.device.as_bytes().to_vec(),
            linked_by: edge.linked_by.as_bytes().to_vec(),
        });
        (links.collect(), self.removed_to_proto())
    }

    pub(crate) fn from_proto(
        first: &[u8],
        said: &[proto::GroupDeviceLink],
        removed: &[proto::RemovedDevice],
    ) -> Result<Self, LinkError> {
        if said.len() > MAX_HELD_LINKS || removed.len() > MAX_REMOVED {
            return Err(LinkError::Malformed("too many devices"));
        }
        let mut links = BTreeMap::new();
        for link in said {
            let edge = Edge {
                device: member(&link.member_id)?,
                linked_by: member(&link.linked_by)?,
            };
            in_order(&mut links, edge, ())?;
        }
        Ok(Self {
            first: member(first)?,
            links,
            removed: read_removed(removed)?,
        })
    }
}

pub(super) fn member(bytes: &[u8]) -> Result<MemberId, LinkError> {
    MemberId::from_bytes(bytes).map_err(|_| LinkError::Malformed("a member id is not valid"))
}

pub(super) fn read_removed(
    said: &[proto::RemovedDevice],
) -> Result<BTreeMap<MemberId, BTreeSet<MemberId>>, LinkError> {
    let mut removed = BTreeMap::new();
    for gone in said {
        let kept: BTreeSet<_> = gone
            .kept_member_ids
            .iter()
            .map(|kept| member(kept))
            .collect::<Result<_, _>>()?;
        if kept.len() != gone.kept_member_ids.len() || kept.len() > MAX_HELD_LINKS {
            return Err(LinkError::Malformed(
                "a kept device named twice, or too many",
            ));
        }
        in_order(&mut removed, member(&gone.member_id)?, kept)?;
    }
    Ok(removed)
}

/// Adds the next entry of a list whose order the format fixes, so that one state
/// has one encoding.
fn in_order<K: Ord, V>(read: &mut BTreeMap<K, V>, key: K, value: V) -> Result<(), LinkError> {
    if read.last_key_value().is_some_and(|(last, _)| *last >= key) {
        return Err(LinkError::Malformed("entries must be in order, each once"));
    }
    read.insert(key, value);
    Ok(())
}

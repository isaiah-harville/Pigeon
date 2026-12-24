// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! What one device said of its person's devices, signed so that others can pass
//! it on (ADR 0024).

use std::collections::BTreeMap;

use super::{DeviceGraph, LinkError, LinkedDevices};
use crate::directory::{AccountName, PersonId};
use crate::identity::{MemberId, Signature, SigningPublicKey};
use crate::wire::proto;
use prost::Message;

const SPOKEN_DOMAIN: &[u8] = b"pigeon.linked-devices.word.v1";

/// What `said_by` signs to say that its person's devices are those of `digest`.
pub(crate) fn spoken_transcript(said_by: &MemberId, digest: &[u8; 32]) -> Vec<u8> {
    [SPOKEN_DOMAIN, said_by.as_bytes(), digest].concat()
}

/// Which devices `by` says are its person's, once every signature holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Word {
    pub(crate) by: MemberId,
    pub(crate) devices: DeviceGraph<()>,
}

impl Word {
    pub(crate) fn person_id(&self) -> PersonId {
        PersonId::of_linked(&self.devices.first_device())
    }
}

/// A statement by a device that the statement itself counts. It has no contact
/// cards: those are for people who have a chat with the devices.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpokenDevices {
    pub(super) devices: LinkedDevices,
    pub(super) said_by: MemberId,
    pub(super) signature: Signature,
}

impl SpokenDevices {
    /// `devices` as `said_by` said it in a chat, where `key` is proven to be its
    /// own. `None` if the device says that it was removed: only someone who
    /// knows its key can check that.
    pub(crate) fn heard(
        devices: &LinkedDevices,
        said_by: MemberId,
        key: &SigningPublicKey,
        signature: &[u8],
    ) -> Result<Option<Self>, LinkError> {
        let signature = read_signature(signature)?;
        key.verify(&spoken_transcript(&said_by, &devices.digest()), &signature)
            .map_err(|_| LinkError::BadSignature)?;
        Ok(devices
            .current()
            .contains(&said_by)
            .then(|| Self::signed(devices, said_by, signature)))
    }

    pub(crate) fn signed(devices: &LinkedDevices, said_by: MemberId, signature: Signature) -> Self {
        let devices = LinkedDevices {
            cards: BTreeMap::new(),
            ..devices.clone()
        };
        Self {
            devices,
            said_by,
            signature,
        }
    }

    /// Reads a statement that someone passed on, and checks every signature in it.
    pub(crate) fn verify(encoded: &[u8]) -> Result<Self, LinkError> {
        let read = Self::from_verified(encoded)?;
        read.devices.check_pruned()?;
        read.devices.check_signatures()?;
        if !read.devices.current().contains(&read.said_by) {
            return Err(LinkError::NotCurrent);
        }
        let keys = read.devices.keys();
        let key = keys.get(&read.said_by).ok_or(LinkError::NotCurrent)?;
        let transcript = spoken_transcript(&read.said_by, &read.devices.digest());
        key.verify(&transcript, &read.signature)
            .map_err(|_| LinkError::BadSignature)?;
        Ok(read)
    }

    /// Reads what [`Self::verify`] accepted before it was stored.
    pub(crate) fn from_verified(encoded: &[u8]) -> Result<Self, LinkError> {
        let said = proto::SignedLinkedDevices::decode(encoded)
            .map_err(|_| LinkError::Malformed("malformed encoding"))?;
        Self::from_proto(&said, None)
    }

    pub(crate) fn encode(&self) -> Vec<u8> {
        self.to_proto().encode_to_vec()
    }

    /// Reads what was verified before it was stored. `held` stands for a
    /// statement that [`Self::to_stored`] left out.
    pub(crate) fn from_stored(
        stored: &proto::SignedLinkedDevices,
        held: &LinkedDevices,
    ) -> Result<Self, LinkError> {
        Self::from_proto(stored, Some(held))
    }

    fn from_proto(
        said: &proto::SignedLinkedDevices,
        held: Option<&LinkedDevices>,
    ) -> Result<Self, LinkError> {
        let devices = match (&said.devices, held) {
            (Some(devices), _) if devices.contact_cards.is_empty() => {
                LinkedDevices::read_links(devices)?
            }
            (None, Some(held)) => held.clone(),
            _ => return Err(LinkError::Malformed("a signed statement without devices")),
        };
        let said_by = super::wire::member(&said.said_by)?;
        let signature = read_signature(&said.signature)?;
        Ok(Self::signed(&devices, said_by, signature))
    }

    fn to_proto(&self) -> proto::SignedLinkedDevices {
        proto::SignedLinkedDevices {
            devices: Some(self.devices.to_proto()),
            said_by: self.said_by.as_bytes().to_vec(),
            signature: self.signature.to_vec(),
        }
    }

    /// Leaves the devices out if they are those of `held`, stored beside it.
    pub(crate) fn to_stored(&self, held: &LinkedDevices) -> proto::SignedLinkedDevices {
        let mut stored = self.to_proto();
        if self.devices.digest() == held.digest() {
            stored.devices = None;
        }
        stored
    }

    pub(crate) fn account(&self) -> AccountName {
        self.devices.account()
    }

    pub(crate) fn digest(&self) -> [u8; 32] {
        self.devices.digest()
    }

    /// The statement without what its signatures prove.
    pub(crate) fn word(&self) -> Word {
        Word {
            by: self.said_by,
            devices: self.devices.graph.shape(),
        }
    }

    fn graph(&self) -> DeviceGraph<()> {
        self.devices.graph.shape()
    }

    pub(super) fn adds_nothing_to(&self, other: &Self) -> bool {
        other.graph().merged(&self.graph()) == other.graph()
    }
}

pub(super) fn read_signature(bytes: &[u8]) -> Result<Signature, LinkError> {
    Signature::from_bytes(bytes).map_err(|_| LinkError::Malformed("a signature is not valid"))
}

/// Statements kept for one person, so that this client can pass them on.
const MAX_SPOKEN: usize = 4;

/// Adds `new` to the statements that together say what is held, and drops those
/// that say nothing more. Groups that missed one get it from its own person.
pub(crate) fn remember_spoken(spoken: &mut Vec<SpokenDevices>, new: SpokenDevices) {
    if spoken
        .iter()
        .any(|held| held.said_by == new.said_by && new.adds_nothing_to(held))
    {
        return;
    }
    spoken.retain(|held| !held.adds_nothing_to(&new));
    spoken.push(new);
    if spoken.len() > MAX_SPOKEN {
        spoken.remove(0);
    }
}

/// The same for a group, where any device can pass statements on. Each device that
/// `is_member` has its own room, so none can push out what another one said.
pub(crate) fn remember_spoken_in_group(
    spoken: &mut Vec<SpokenDevices>,
    new: SpokenDevices,
    is_member: impl Fn(&MemberId) -> bool,
) {
    let room = |by: &MemberId| is_member(by).then_some(*by);
    let own = room(&new.said_by);
    let (mut shared, kept): (Vec<_>, Vec<_>) = std::mem::take(spoken)
        .into_iter()
        .partition(|held| room(&held.said_by) == own);
    remember_spoken(&mut shared, new);
    spoken.extend(kept);
    spoken.extend(shared);
}

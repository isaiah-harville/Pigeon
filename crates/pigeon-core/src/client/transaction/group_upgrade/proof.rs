// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Who may upgrade a group: the owner's device, or another device of the owner's
//! person. That one shows its person's devices, and that the owner's device said
//! itself that it is one of them. The links alone would not show that, because the
//! owner's device may have cancelled its link after it agreed.

use prost::Message;

use crate::Error;
use crate::client::transaction::PigeonClient;
use crate::client::transaction::persons::{own_device_words, own_links};
use crate::directory::{LinkedDevices, SpokenDevices, person_named_by};
use crate::group::PigeonGroupPolicy;
use crate::identity::{MemberId, SecureIdentity, SigningPublicKey};
use crate::storage::StateStore;
use crate::wire::proto;

/// Why this device may upgrade a group.
pub(super) enum OwnerClaim {
    Owner(Option<Box<LinkedDevices>>),
    /// The owner's person has these devices. Its word shows that, unless the owner's
    /// device is their first one.
    Linked(Box<LinkedDevices>, Option<proto::DeviceWord>),
}

#[derive(Default)]
pub(super) struct OwnerProof {
    pub(super) linked_devices: Vec<u8>,
    pub(super) owner_word: Vec<u8>,
}

impl<S: StateStore, I: SecureIdentity> PigeonClient<S, I> {
    pub(super) fn owner_claim(
        &self,
        state: &proto::ClientCheckpoint,
        policy: &PigeonGroupPolicy,
    ) -> Result<Option<OwnerClaim>, Error> {
        let local = self.member_id()?;
        if !self.reads_linked_groups(state)? {
            return Ok(None);
        }
        let own = own_links(state)?;
        let owner = MemberId::of(&policy.owner());
        let Some(own) = own else {
            return Ok((owner == local).then_some(OwnerClaim::Owner(None)));
        };
        if !own.current().contains(&local) {
            return Ok(None);
        }
        if owner == local {
            return Ok(Some(OwnerClaim::Owner(Some(Box::new(own)))));
        }
        if own.first_device() == owner {
            return Ok(Some(OwnerClaim::Linked(Box::new(own), None)));
        }
        let word = own_device_words(state)?
            .into_iter()
            .find(|word| word.said_by == owner.as_bytes());
        Ok(word.map(|word| OwnerClaim::Linked(Box::new(own), Some(word))))
    }

    pub(super) fn prove(&self, claim: OwnerClaim) -> Result<OwnerProof, Error> {
        let (own, word) = match claim {
            OwnerClaim::Owner(None) => return Ok(OwnerProof::default()),
            OwnerClaim::Owner(Some(own)) => (own, None),
            OwnerClaim::Linked(own, word) => (own, word),
        };
        Ok(OwnerProof {
            linked_devices: self.speak(&own)?.encode(),
            owner_word: word.map_or_else(Vec::new, |word| word.encode_to_vec()),
        })
    }

    pub(super) fn may_upgrade(
        &self,
        state: &proto::ClientCheckpoint,
        policy: &PigeonGroupPolicy,
        sender: SigningPublicKey,
        offer: &proto::GroupUpgradeOffer,
    ) -> Result<bool, Error> {
        let device = MemberId::of(&sender);
        if self.knows_removed(state, &device)? {
            return Ok(false);
        }
        if sender == policy.owner() {
            return Ok(true);
        }
        let said = SpokenDevices::verify(&offer.linked_devices)?.word();
        if said.by != device {
            return Ok(false);
        }
        let first = said.devices.first_device();
        if first == MemberId::of(&policy.owner()) {
            return Ok(true);
        }
        let word = proto::DeviceWord::decode(offer.owner_word.as_slice())
            .map_err(|_| Error::MalformedBundle)?;
        Ok(person_named_by(&word, &policy.owner())? == first)
    }
}

// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! Capabilities a replacement retired. A member whose session was down when
//! its capability was replaced learns its new capability id only from the
//! commit in the coordinator log, so a replaced capability can still
//! authenticate and read that log, and nothing else: no messages, no appends,
//! no submissions, no control. It loses even that after
//! `replaced_capability_ttl_secs`, or once [`REPLACED_GENERATIONS`] later
//! replacements have landed. The log holds MLS commits encrypted to the
//! group, which a former holder could read before its replacement anyway.

use std::collections::HashMap;

use super::{
    CapabilityState, Config, GroupCapability, Store, StoredGroup, CAPABILITY_ID_BYTES,
    GROUP_ID_BYTES,
};
use crate::signing::PublicKey;

/// How many replacements a retired capability outlives.
pub const REPLACED_GENERATIONS: u64 = 16;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct ReplacedCapability {
    pub public_key: PublicKey,
    pub replaced_at: u64,
    /// The authorization generation the replacement that retired it moved to.
    pub replaced_generation: u64,
}

impl ReplacedCapability {
    fn live(&self, now: u64, generation: u64, ttl_secs: u64) -> bool {
        now < self.replaced_at.saturating_add(ttl_secs)
            && generation.saturating_sub(self.replaced_generation) < REPLACED_GENERATIONS
    }
}

impl StoredGroup {
    /// Moves every capability of `previous` whose id the current set no
    /// longer holds into the replaced set, then keeps only live replaced
    /// capabilities, newest first, at most one full capability set's worth.
    pub(super) fn retire(
        &mut self,
        previous: HashMap<[u8; CAPABILITY_ID_BYTES], CapabilityState>,
        now: u64,
        config: &Config,
    ) {
        let generation = self.authorization_generation;
        for (capability_id, state) in previous {
            if !self.capabilities.contains_key(&capability_id) {
                self.replaced.insert(
                    capability_id,
                    ReplacedCapability {
                        public_key: state.public_key,
                        replaced_at: now,
                        replaced_generation: generation,
                    },
                );
            }
        }
        let current = &self.capabilities;
        self.replaced.retain(|id, _| !current.contains_key(id));
        self.prune_replaced(now, config);
        if self.replaced.len() > config.max_capabilities_per_group {
            let mut newest: Vec<_> = self.replaced.drain().collect();
            newest.sort_by_key(|(_, replaced)| std::cmp::Reverse(replaced.replaced_generation));
            newest.truncate(config.max_capabilities_per_group);
            self.replaced = newest.into_iter().collect();
        }
    }

    /// Drops replaced capabilities past their time or generation bound.
    /// Returns whether any were dropped.
    pub(super) fn prune_replaced(&mut self, now: u64, config: &Config) -> bool {
        let before = self.replaced.len();
        let generation = self.authorization_generation;
        self.replaced.retain(|_, replaced| {
            replaced.live(now, generation, config.replaced_capability_ttl_secs)
        });
        self.replaced.len() != before
    }

    pub(super) fn replaced_key(
        &self,
        capability_id: &[u8; CAPABILITY_ID_BYTES],
        now: u64,
        config: &Config,
    ) -> Option<PublicKey> {
        self.replaced
            .get(capability_id)
            .filter(|replaced| {
                replaced.live(
                    now,
                    self.authorization_generation,
                    config.replaced_capability_ttl_secs,
                )
            })
            .map(|replaced| replaced.public_key)
    }
}

impl Store {
    /// Whether `capability` is a replaced one that may still read the
    /// coordinator log.
    pub fn is_replaced(&self, capability: &GroupCapability, now: u64) -> bool {
        self.groups
            .get(&capability.coordination_id)
            .and_then(|group| group.replaced_key(&capability.capability_id, now, &self.config))
            == Some(capability.public_key)
    }

    /// Whether `capability` may read the group's coordinator log: a current
    /// reader, or a replaced capability within its bounds.
    pub fn can_read_coordinator(&self, capability: &GroupCapability, now: u64) -> bool {
        self.can_read(capability) || self.is_replaced(capability, now)
    }

    pub(super) fn replaced_capability(
        &self,
        coordination_id: [u8; GROUP_ID_BYTES],
        capability_id: [u8; CAPABILITY_ID_BYTES],
        now: u64,
    ) -> Option<GroupCapability> {
        self.groups
            .get(&coordination_id)
            .and_then(|group| group.replaced_key(&capability_id, now, &self.config))
            .map(|public_key| GroupCapability {
                coordination_id,
                capability_id,
                public_key,
            })
    }
}

// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Messages the client sends without the host: a card update after a relay
//! change, and the acceptance that adding a requester sends. The host never
//! learns their ids, so it is not told when they are delivered either. Each
//! id derives from a kept seed and its recipient, which is enough to
//! recognize the receipt.

use pigeon_core::MemberId;

use super::{derived_uuid, Client};

/// Seeds kept: one per relay change or automatic acceptance.
const MAX_SEEDS: usize = 256;

impl Client {
    /// Remembers `seed`. The caller seals the directory.
    pub(super) fn note_quiet_seed(&mut self, seed: &str) {
        let seeds = &mut self.directory.quiet_seeds;
        if seeds.iter().any(|known| known == seed) {
            return;
        }
        if seeds.len() >= MAX_SEEDS {
            seeds.remove(0);
        }
        seeds.push(seed.to_owned());
    }

    /// Whether the client sent `message_id` to `recipient` on its own.
    pub(super) fn sent_quietly(&self, recipient: &MemberId, message_id: &str) -> bool {
        self.directory
            .quiet_seeds
            .iter()
            .any(|seed| quiet_id(seed, recipient) == message_id)
    }
}

pub(super) fn quiet_id(seed: &str, recipient: &MemberId) -> String {
    derived_uuid(
        &[
            b"card-update:".as_slice(),
            seed.as_bytes(),
            recipient.as_bytes(),
        ]
        .concat(),
    )
}

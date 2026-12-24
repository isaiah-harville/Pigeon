// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

use super::{Client, ClientError, HeldNote};

impl Client {
    /// Finishes what stopped part way because the host's key store could not
    /// be read: a change to a contact, telling contacts about new relays,
    /// delivery receipts for group messages, a change of someone's devices in a
    /// group, a group's upgrade, or a send that history had noted.
    /// A host with its own key store calls it when the keys are readable
    /// again, such as after an unlock. While they are not, it leaves them for
    /// the next call and succeeds. Returns whether a relay was refused an
    /// envelope meanwhile, so connecting again gets it at once instead of at
    /// the relay's next retry.
    pub fn keys_available(&mut self) -> Result<bool, ClientError> {
        for finish in [
            Self::finish_contact_step,
            Self::finish_announcing_move,
            Self::finish_sends,
            Self::resume_group_upgrades,
        ] {
            match finish(self) {
                Err(error) if error.needs_keys() => return Ok(false),
                finished => finished?,
            }
        }
        self.resume_group_syncs();
        if self.held_link_note == HeldNote::NeedsKeys {
            self.held_link_note = HeldNote::Ready;
        }
        if std::mem::take(&mut self.receipts_need_keys) {
            self.schedule_kept_group_receipts()?;
        }
        Ok(std::mem::take(&mut self.refused_for_keys))
    }
}

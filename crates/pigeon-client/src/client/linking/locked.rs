// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! What about linking waits while the host's keys are locked.

use crate::client::{Client, ClientError};

/// A note about linking that `next_event` passed over, as the keys were locked.
#[derive(Default, PartialEq, Eq)]
pub(crate) enum HeldNote {
    #[default]
    None,
    NeedsKeys,
    /// The keys are back, and the host is to ask for events again.
    Ready,
}

impl Client {
    /// What about linking waits for no event. While the host's keys are locked it
    /// waits for the next call, so that messages go on arriving. Returns whether
    /// it did anything.
    pub(in crate::client) fn catch_up_linking(&mut self) -> Result<bool, ClientError> {
        let ended = unless_locked(self.drop_expired_link())?;
        Ok(unless_locked(self.tell_linked_devices())? || ended)
    }
}

pub(super) fn unless_locked<T: Default>(done: Result<T, ClientError>) -> Result<T, ClientError> {
    match done {
        Err(error) if error.needs_keys() => Ok(T::default()),
        done => done,
    }
}

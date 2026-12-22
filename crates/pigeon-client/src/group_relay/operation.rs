// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

use super::plan::{Effect, EffectAction};
use super::wire::ClientFrame;

/// One request to the relay.
#[derive(Clone, Debug, PartialEq)]
pub enum Operation {
    Effect(Effect),
    /// Entries after the relay's cursor for this capability.
    FetchMessages,
    /// Moves the relay's cursor past entries the core has durably applied.
    Advance(u64),
    /// Coordinator candidates after this sequence.
    FetchCoordinator(u64),
}

impl Operation {
    /// The request's frame on a protocol 10 (`quiet_and_live`) or 9 session.
    /// A coordinator fetch the core asked for reads after
    /// `coordinator_sequence`, the group's sequence when it is sent.
    pub fn frame(&self, coordinator_sequence: u64, quiet_and_live: bool) -> ClientFrame {
        match self {
            Self::Effect(effect) => effect.action.frame(coordinator_sequence, quiet_and_live),
            // The relay reads from the later of this and its stored cursor.
            Self::FetchMessages => ClientFrame::Fetch { after_cursor: 0 },
            Self::Advance(sequence) => ClientFrame::Advance {
                sequence: *sequence,
            },
            Self::FetchCoordinator(sequence) => ClientFrame::CoordinatorFetch {
                after_sequence: *sequence,
            },
        }
    }
    /// What the relay is asked for, to name in an error.
    pub(super) fn name(&self) -> &'static str {
        match self {
            Self::FetchMessages => "a fetch",
            Self::Advance(_) => "an advance",
            Self::FetchCoordinator(_) => "a coordinator fetch",
            Self::Effect(effect) => match effect.action {
                EffectAction::Append { .. } if effect.is_live() => "a signal",
                EffectAction::Append { .. } => "an append",
                EffectAction::Register(_) => "a registration",
                EffectAction::Control(_) => "a capability change",
                EffectAction::Submit { .. } => "a coordinator submission",
                EffectAction::FetchCoordinator => "a coordinator fetch",
                EffectAction::DepositWelcome { .. } => "a Welcome deposit",
            },
        }
    }
}

// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Getting old messages back after every device is lost, with one key that the
//! user wrote down.
//!
//! The backup is the history store itself. Beside its entries, each device
//! keeps a [`RecoveryCopy`]: its history keys, sealed to the recovery key.

mod key;
mod ring;
mod setup;
mod state;
mod steps;
mod wire;

pub use key::RecoveryKey;
pub(crate) use ring::KeyRing;
pub use setup::{RecoveryCopy, Setup as RecoverySetup};
pub(super) use state::RecoveryState;
pub use state::{RecoveryPhase, RecoveryStatus};
pub use steps::HistoryBackup;

pub(super) use super::error::RecoveryError;

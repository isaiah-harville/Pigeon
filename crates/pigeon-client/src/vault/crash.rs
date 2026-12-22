// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Stops this thread's vault writes part way, as a crash would, for tests that
//! try every point.

use std::cell::Cell;

use super::VaultError;

thread_local! {
    static STEPS_LEFT: Cell<Option<usize>> = const { Cell::new(None) };
}

/// Runs `work` with every write after the first `steps` failing. The one that
/// fails first leaves part of its file if the file is new. Returns the result
/// and whether any write failed.
pub(crate) fn after<T>(steps: usize, work: impl FnOnce() -> T) -> (T, bool) {
    STEPS_LEFT.set(Some(steps));
    let result = work();
    let crashed = STEPS_LEFT.replace(None) == Some(0) && FAILED.replace(false);
    (result, crashed)
}

thread_local! {
    static FAILED: Cell<bool> = const { Cell::new(false) };
}

pub(super) fn step() -> Result<(), VaultError> {
    match STEPS_LEFT.get() {
        None => Ok(()),
        Some(0) => {
            FAILED.set(true);
            Err(error())
        }
        Some(left) => {
            STEPS_LEFT.set(Some(left - 1));
            Ok(())
        }
    }
}

pub(super) fn error() -> VaultError {
    VaultError::Io(std::io::Error::other("crashed here"))
}

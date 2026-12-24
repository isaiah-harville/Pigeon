// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! The texts of the two QR codes: a new device shows one, or a device that the
//! user already has shows the other. Each has a space and no URL
//! scheme, so no camera app opens it, and it is no contact card either.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;

use super::state::Secret;
use crate::card::{self, VerifiedCard};
use crate::client::ClientError;

/// Which device shows the code. One kind is never read as the other, or someone
/// could scan their phone into a stranger's devices while they mean to add one.
#[derive(Clone, Copy)]
pub(super) enum ShownBy {
    New,
    Existing,
}

/// Many times what a card with its four longest relay URLs needs.
const MAX_TEXT_BYTES: usize = 16 * 1024;

impl ShownBy {
    fn prefix(self) -> &'static str {
        match self {
            Self::New => "pigeon-link 1 ",
            Self::Existing => "pigeon-link-to 1 ",
        }
    }

    fn refusal(self) -> ClientError {
        ClientError::NotAllowed(match self {
            Self::New => "that is not the code a new device shows to be linked",
            Self::Existing => "that is not the code a device of yours shows to link a new one",
        })
    }
}

pub(super) fn encode(shown_by: ShownBy, secret: &Secret, card: &[u8]) -> String {
    format!(
        "{}{}",
        shown_by.prefix(),
        STANDARD.encode([secret.as_slice(), card].concat())
    )
}

pub(super) fn decode(shown_by: ShownBy, text: &str) -> Result<(Secret, VerifiedCard), ClientError> {
    let text = text.trim();
    let payload = text
        .strip_prefix(shown_by.prefix())
        .filter(|payload| payload.len() <= MAX_TEXT_BYTES)
        .ok_or(shown_by.refusal())?;
    let bytes = STANDARD.decode(payload).map_err(|_| shown_by.refusal())?;
    let (secret, card) = bytes.split_first_chunk().ok_or(shown_by.refusal())?;
    let card = card::verify(card).map_err(|_| shown_by.refusal())?;
    Ok((*secret, card))
}

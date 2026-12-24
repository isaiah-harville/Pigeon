// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! The text of the QR code a new device shows. It has a space and no URL
//! scheme, so no camera app opens it, and it is no contact card either.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;

use super::state::Secret;
use crate::card::{self, VerifiedCard};
use crate::client::ClientError;

const PREFIX: &str = "pigeon-link 1 ";
/// Many times what a card with its four longest relay URLs needs.
const MAX_TEXT_BYTES: usize = 16 * 1024;
const NOT_A_LINK_CODE: ClientError =
    ClientError::NotAllowed("that is not the code a new device shows to be linked");

pub(super) fn encode(secret: &Secret, card: &[u8]) -> String {
    format!(
        "{PREFIX}{}",
        STANDARD.encode([secret.as_slice(), card].concat())
    )
}

pub(super) fn decode(text: &str) -> Result<(Secret, VerifiedCard), ClientError> {
    let text = text.trim();
    let payload = text
        .strip_prefix(PREFIX)
        .filter(|payload| payload.len() <= MAX_TEXT_BYTES)
        .ok_or(NOT_A_LINK_CODE)?;
    let bytes = STANDARD.decode(payload).map_err(|_| NOT_A_LINK_CODE)?;
    let (secret, card) = bytes.split_first_chunk().ok_or(NOT_A_LINK_CODE)?;
    let card = card::verify(card).map_err(|_| NOT_A_LINK_CODE)?;
    Ok((*secret, card))
}

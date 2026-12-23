// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! Size limits for relay traffic. Group limits derive from the largest MLS
//! object a client produces; mailbox limits from the largest mailbox
//! ciphertext. Before a socket authenticates it accepts only what the
//! handshake needs, so an unauthenticated client cannot pin a group-sized
//! buffer.

use crate::mailbox::store::MAX_CIPHERTEXT_LEN;
use crate::signing::{PUBLIC_KEY_BYTES, SIGNATURE_BYTES};

const SIGNATURE_BASE64_BYTES: usize = SIGNATURE_BYTES.div_ceil(3) * 4;

/// The largest MLS object `pigeon-core` produces (`MAX_MLS_OBJECT_BYTES`). A
/// 128-member group's Welcome and commits inline every member's ML-DSA-65 keys;
/// the largest, the Welcome, measures 2.60 MB, so this leaves 1.6x headroom.
/// It must equal the core's limit, or the relay refuses objects clients send.
pub const MAX_MLS_OBJECT_BYTES: usize = 4 * 1024 * 1024;

/// One opaque group entry or coordinator candidate: an MLS object plus the
/// client's envelope around it, the same allowance `pigeon-core` gives a
/// client command over its MLS object.
pub const MAX_GROUP_ITEM_BYTES: usize = MAX_MLS_OBJECT_BYTES + 256 * 1024;

/// One group WebSocket frame: a base64-encoded item plus JSON field names and
/// metadata. Applies in both directions.
pub const MAX_GROUP_FRAME_BYTES: usize = MAX_GROUP_ITEM_BYTES.div_ceil(3) * 4 + 64 * 1024;

/// One `auth` frame: a hex ML-DSA-65 public key, a base64 signature, and JSON
/// field names.
pub const MAX_AUTH_FRAME_BYTES: usize = 2 * PUBLIC_KEY_BYTES + SIGNATURE_BASE64_BYTES + 256;

/// Capabilities in one group registration: `pigeon-core`'s `MAX_GROUP_MEMBERS`.
pub const MAX_GROUP_CAPABILITIES: usize = 128;

/// Devices one person can list: `pigeon-core`'s `MAX_LISTED_DEVICES`.
const MAX_LISTED_DEVICES: u32 = 8;

/// The most devices that fetch one 1:1 attachment: all of both people's, but
/// the one that uploaded it. The sender is anonymous, so the relay could not
/// trust a count from it, and allows this many for every 1:1 attachment
/// without learning how many devices a chat has.
pub const MAX_DIRECT_READERS: u32 = 2 * MAX_LISTED_DEVICES - 1;

/// One capability in a registration: hex key, hex ID, flags, and field names.
const CAPABILITY_WIRE_BYTES: usize = 2 * PUBLIC_KEY_BYTES + 2 * 32 + 128;

/// A group socket's frame limit before it authenticates. The largest frame
/// it needs then is a `register` for a full group, which carries every
/// capability key; `hello`, `authenticate`, and `auth` are far smaller.
pub const MAX_GROUP_PRE_AUTH_FRAME_BYTES: usize = MAX_GROUP_CAPABILITIES * CAPABILITY_WIRE_BYTES
    + 2 * PUBLIC_KEY_BYTES
    + SIGNATURE_BASE64_BYTES
    + 1024;

/// The largest invite envelope `pigeon-core` accepts
/// (`MAX_GROUP_INVITE_CIPHERTEXT_BYTES`), 64 KiB, as the base64 text clients
/// publish. The largest envelope a client sends is the joiner's material, an
/// ML-KEM-768/ML-DSA-65 KeyPackage and member keys: 48,499 bytes, 64,668 as
/// base64, so this leaves 1.35x headroom.
pub const DEFAULT_INVITE_ENTRY_BYTES: usize = (64 * 1024_usize).div_ceil(3) * 4;

/// A mailbox or invite socket's frame limit, before and after it
/// authenticates: one `publish` of the largest ciphertext plus its recipient,
/// request ID, and field names.
pub const MAX_MAILBOX_FRAME_BYTES: usize = MAX_CIPHERTEXT_LEN + 1024;

/// One attachment blob: a sealed 1 MiB chunk plus its 16-byte AES-GCM tag.
pub const MAX_BLOB_BYTES: usize = 1024 * 1024 + 16;

/// A `/blob/ws` text frame. The largest, a `put_group`, carries a base64
/// ML-DSA-65 signature and four hex fields.
pub const MAX_BLOB_TEXT_FRAME_BYTES: usize = 16 * 1024;

const _: () = assert!(MAX_AUTH_FRAME_BYTES <= MAX_MAILBOX_FRAME_BYTES);
const _: () = assert!(MAX_AUTH_FRAME_BYTES <= MAX_GROUP_PRE_AUTH_FRAME_BYTES);
const _: () = assert!(MAX_GROUP_PRE_AUTH_FRAME_BYTES <= MAX_GROUP_FRAME_BYTES);

#[cfg(test)]
mod tests {
    use base64::engine::general_purpose::STANDARD as B64;
    use base64::Engine;

    use super::*;

    #[test]
    fn largest_item_fits_one_frame_as_base64_json() {
        let item = vec![0xff_u8; MAX_GROUP_ITEM_BYTES];
        let frame = serde_json::json!({
            "type": "coordinator_candidates",
            "candidates": [{
                "receipt": {
                    "coordination_id": "00".repeat(32),
                    "sequence": u64::MAX,
                    "prior_receipt_hash": "00".repeat(32),
                    "claimed_base_epoch": u64::MAX,
                    "entry_hash": "00".repeat(32),
                    "signature": B64.encode([0_u8; crate::signing::SIGNATURE_BYTES]),
                },
                "candidate": B64.encode(&item),
                "timestamp": u64::MAX,
            }],
        });
        assert!(serde_json::to_vec(&frame).unwrap().len() <= MAX_GROUP_FRAME_BYTES);
    }

    #[test]
    fn largest_welcome_drop_fits_one_frame_each_way() {
        let welcome = B64.encode(vec![0xff_u8; MAX_GROUP_ITEM_BYTES]);
        let reply = crate::group::protocol::GroupServerMsg::WelcomeDrop {
            locator: "00".repeat(32),
            welcome: welcome.clone(),
        };
        assert!(serde_json::to_vec(&reply).unwrap().len() <= MAX_GROUP_FRAME_BYTES);
        let deposit = serde_json::json!({
            "type": "deposit_welcome",
            "locator": "00".repeat(32),
            "welcome": welcome,
            "readers": u32::MAX,
        });
        assert!(serde_json::to_vec(&deposit).unwrap().len() <= MAX_GROUP_FRAME_BYTES);
    }

    fn hex_key() -> String {
        "ab".repeat(PUBLIC_KEY_BYTES)
    }

    #[test]
    fn full_group_registration_fits_the_pre_auth_frame() {
        let capabilities = (0..MAX_GROUP_CAPABILITIES)
            .map(|_| {
                serde_json::json!({
                    "capability_id": "00".repeat(32),
                    "public_key": hex_key(),
                    "can_append": false,
                    "can_read": false,
                    "can_control": false,
                })
            })
            .collect::<Vec<_>>();
        let frame = serde_json::json!({
            "type": "register",
            "coordination_id": "00".repeat(32),
            "authorization_generation": u64::MAX,
            "permanent_controller_public_key": hex_key(),
            "capabilities": capabilities,
            "signature": B64.encode([0_u8; SIGNATURE_BYTES]),
            "admission_solution": B64.encode([0_u8; 8]),
        });
        assert!(serde_json::to_vec(&frame).unwrap().len() <= MAX_GROUP_PRE_AUTH_FRAME_BYTES);
    }

    #[test]
    fn largest_put_group_fits_one_blob_text_frame() {
        let put = serde_json::json!({
            "type": "put_group",
            "locator": "00".repeat(32),
            "coordination_id": "00".repeat(32),
            "capability_id": "00".repeat(32),
            "readers": u32::MAX,
            "signature": B64.encode([0_u8; SIGNATURE_BYTES]),
            "size": u64::MAX,
        });
        assert!(serde_json::to_vec(&put).unwrap().len() <= MAX_BLOB_TEXT_FRAME_BYTES);
    }

    #[test]
    fn auth_and_largest_publish_fit_the_mailbox_frame() {
        let auth = serde_json::json!({
            "type": "auth",
            "public_key": hex_key(),
            "signature": B64.encode([0_u8; SIGNATURE_BYTES]),
        });
        assert!(serde_json::to_vec(&auth).unwrap().len() <= MAX_AUTH_FRAME_BYTES);
        let publish = serde_json::json!({
            "type": "invite_publish",
            "recipient": "00".repeat(32),
            "ciphertext": "A".repeat(MAX_CIPHERTEXT_LEN),
            "request_id": "r".repeat(128),
        });
        assert!(serde_json::to_vec(&publish).unwrap().len() <= MAX_MAILBOX_FRAME_BYTES);
    }
}

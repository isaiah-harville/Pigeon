// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! Size limits for group traffic, derived from the largest MLS object a client
//! produces so no other limit can fall below it.

/// The largest MLS object `pigeon-core` produces (`MAX_MLS_OBJECT_BYTES`). A
/// 128-member group's Welcome and commits inline every member's ML-DSA-65 keys.
pub const MAX_MLS_OBJECT_BYTES: usize = 4 * 1024 * 1024;

/// One opaque group entry or coordinator candidate: an MLS object plus the
/// client's envelope around it, the same allowance `pigeon-core` gives a
/// client command over its MLS object.
pub const MAX_GROUP_ITEM_BYTES: usize = MAX_MLS_OBJECT_BYTES + 256 * 1024;

/// One group WebSocket frame: a base64-encoded item plus JSON field names and
/// metadata. Applies in both directions.
pub const MAX_GROUP_FRAME_BYTES: usize = MAX_GROUP_ITEM_BYTES.div_ceil(3) * 4 + 64 * 1024;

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
}

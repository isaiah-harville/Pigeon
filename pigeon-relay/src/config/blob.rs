// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

use super::{at_most, parse_u64, ConfigError, DEFAULT_TTL_SECS};
use crate::blob::{Config as BlobConfig, MAX_BLOBS_PER_SCOPE};
use crate::limits::MAX_BLOB_BYTES;

const SCOPE_BYTES: &str = "PIGEON_RELAY_BLOB_SCOPE_BYTES";

pub(super) fn blob_config(
    lookup: &mut impl FnMut(&str) -> Option<String>,
) -> Result<BlobConfig, ConfigError> {
    let config = BlobConfig {
        ttl_secs: parse_u64(lookup, "PIGEON_RELAY_BLOB_TTL_SECS", DEFAULT_TTL_SECS)?,
        max_scope_bytes: parse_u64(lookup, SCOPE_BYTES, 1 << 30)?,
        max_blobs_per_scope: MAX_BLOBS_PER_SCOPE,
        max_total_bytes: parse_u64(lookup, "PIGEON_RELAY_BLOB_TOTAL_BYTES", 10 << 30)?,
    };
    at_most(
        "PIGEON_RELAY_BLOB_TTL_SECS",
        config.ttl_secs,
        365 * 24 * 3600,
        "must be at most one year",
    )?;
    if config.max_scope_bytes < MAX_BLOB_BYTES as u64 {
        return Err(ConfigError::new(
            SCOPE_BYTES,
            "must hold at least one blob (1048592 bytes)",
        ));
    }
    at_most(
        SCOPE_BYTES,
        config.max_scope_bytes,
        config.max_total_bytes,
        "must not exceed PIGEON_RELAY_BLOB_TOTAL_BYTES",
    )?;
    Ok(config)
}

// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

use super::ConfigError;
use crate::signing::SEED_BYTES;

pub(super) fn parse_u64(
    lookup: &mut impl FnMut(&str) -> Option<String>,
    variable: &'static str,
    default: u64,
) -> Result<u64, ConfigError> {
    let Some(value) = lookup(variable) else {
        return Ok(default);
    };
    let parsed = value
        .parse::<u64>()
        .map_err(|_| ConfigError::new(variable, "must be a positive integer"))?;
    if parsed == 0 {
        return Err(ConfigError::new(variable, "must be greater than zero"));
    }
    Ok(parsed)
}

pub(super) fn parse_usize(
    lookup: &mut impl FnMut(&str) -> Option<String>,
    variable: &'static str,
    default: usize,
) -> Result<usize, ConfigError> {
    let parsed = parse_u64(lookup, variable, default as u64)?;
    usize::try_from(parsed).map_err(|_| ConfigError::new(variable, "does not fit this platform"))
}

pub(super) fn parse_seed(
    value: Option<String>,
    variable: &'static str,
) -> Result<Option<[u8; SEED_BYTES]>, ConfigError> {
    let Some(value) = value else {
        return Ok(None);
    };
    let decoded = hex::decode(value)
        .map_err(|_| ConfigError::new(variable, "must be 64 hexadecimal characters"))?;
    let seed = decoded
        .try_into()
        .map_err(|_| ConfigError::new(variable, "must encode exactly 32 bytes"))?;
    Ok(Some(seed))
}

pub(super) fn at_most<T: PartialOrd>(
    variable: &'static str,
    value: T,
    limit: T,
    reason: &'static str,
) -> Result<(), ConfigError> {
    if value > limit {
        return Err(ConfigError::new(variable, reason));
    }
    Ok(())
}

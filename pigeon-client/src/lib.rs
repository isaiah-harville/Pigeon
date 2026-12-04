// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! A headless Pigeon client: the sealed vault, the messaging engine over
//! `pigeon-core`, and the relay hub. It has no terminal code; the `pigeon`
//! terminal client is built on it.

pub mod card;
pub mod engine;
pub mod identity;
pub mod relay;
pub mod tls;
pub mod vault;

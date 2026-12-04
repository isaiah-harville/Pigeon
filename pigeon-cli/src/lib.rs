// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! The library behind the `pigeon` terminal client: the sealed vault, the
//! messaging engine over `pigeon-core`, the relay hub, and the terminal chat.

pub mod card;
pub mod chat;
pub mod connect;
pub mod display;
pub mod engine;
pub mod identity;
pub mod relay;
pub mod tls;
pub mod vault;

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

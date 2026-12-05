// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! A headless Pigeon client: the sealed vault, the client over `pigeon-core`
//! with its contact directory and event stream, and the relay hub. It has no
//! terminal code and keeps no message history; the host does (see [`event`]).
//! The `pigeon` terminal client is built on it.

pub mod card;
pub mod client;
pub mod directory;
pub mod event;
pub mod group_relay;
pub mod identity;
mod invite;
pub mod relay;
pub mod route;
pub mod tls;
pub mod vault;

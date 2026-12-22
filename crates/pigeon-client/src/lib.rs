// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! A headless Pigeon client: the sealed vault, the client over `pigeon-core`
//! with its contact directory and event stream, and the relay hub. It has no
//! terminal code. The host keeps message history (see [`event`]), unless it asks
//! the client to ([`history`]).
//! The `pigeon` terminal client is built on it.

#[cfg(feature = "runtime")]
pub mod attachment;
pub mod card;
#[cfg(feature = "runtime")]
pub mod change;
#[cfg(feature = "runtime")]
pub mod client;
#[cfg(feature = "runtime")]
pub mod directory;
#[cfg(feature = "runtime")]
pub mod event;
#[cfg(feature = "runtime")]
pub mod group_relay;
#[cfg(feature = "runtime")]
pub mod history;
#[cfg(feature = "runtime")]
pub mod identity;
#[cfg(feature = "runtime")]
mod invite;
#[cfg(feature = "runtime")]
pub mod relay;
pub mod route;
#[cfg(feature = "runtime")]
pub mod spool;
#[cfg(feature = "runtime")]
pub mod tasks;
#[cfg(feature = "runtime")]
pub mod tls;
#[cfg(feature = "runtime")]
pub mod vault;
#[cfg(feature = "runtime")]
pub mod wake;

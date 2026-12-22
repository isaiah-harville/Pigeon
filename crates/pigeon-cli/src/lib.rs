// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! The terminal side of the `pigeon` client: the interactive chat, how
//! events print, message history, and waiting on the relay hub. The vault,
//! client, contact directory, and relay hub live in `pigeon-client`.

pub mod chat;
pub mod connect;
pub mod display;
pub mod files;
pub mod history;

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[cfg(test)]
mod test_support;

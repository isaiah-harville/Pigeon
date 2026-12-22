// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

use std::sync::Arc;
use std::time::{Duration, Instant};

use rustls::ClientConfig;

use super::{connect, LinkError};

/// What an anonymous connection to a relay found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Probe {
    /// The mailbox protocol the relay chose.
    pub protocol: u32,
    /// How long connecting and agreeing on it took.
    pub took: Duration,
}

/// Connects to `url`, agrees on a protocol, and leaves. It names no mailbox
/// and authenticates nothing, so the relay learns only this device's network
/// address. `tls` comes from [`crate::tls::client_config`].
pub async fn probe(url: &str, tls: &Arc<ClientConfig>) -> Result<Probe, LinkError> {
    let started = Instant::now();
    let (_, protocol) = connect(url, tls).await?;
    Ok(Probe {
        protocol,
        took: started.elapsed(),
    })
}

// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! TLS to relays. Message content never depends on it, but the relay
//! connection carries metadata, so the key exchange offers the hybrid
//! `X25519MLKEM768` group first: client TLS stacks offer no ML-KEM-only group
//! (ADR 0002). A relay that cannot do the hybrid group falls back to X25519.

use rustls::crypto::{aws_lc_rs, CryptoProvider};

/// The rustls provider every `wss://` connection uses.
pub fn provider() -> CryptoProvider {
    aws_lc_rs::default_provider()
}

/// Installs [`provider`] for the process. Must run before the first `wss://`
/// connection; a second call leaves the first provider in place.
pub fn install() {
    let _ = provider().install_default();
}

#[cfg(test)]
mod tests {
    use rustls::NamedGroup;

    use super::*;

    #[test]
    fn the_hybrid_post_quantum_group_is_offered_first() {
        let groups: Vec<NamedGroup> = provider().kx_groups.iter().map(|g| g.name()).collect();
        assert_eq!(groups.first(), Some(&NamedGroup::X25519MLKEM768));
    }
}

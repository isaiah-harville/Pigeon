// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! TLS to relays. Message content never depends on it, but the relay
//! connection carries metadata, so the key exchange is the hybrid
//! `X25519MLKEM768` group and nothing else: client TLS stacks offer no
//! ML-KEM-only group, and a classical group is not a fallback (ADR 0002). A
//! relay whose TLS endpoint cannot negotiate it is refused.

use rustls::crypto::{aws_lc_rs, CryptoProvider};
use rustls::AlertDescription;
use tokio_tungstenite::tungstenite::Error as WsError;

/// The rustls provider every `wss://` connection uses.
pub fn provider() -> CryptoProvider {
    CryptoProvider {
        kx_groups: vec![aws_lc_rs::kx_group::X25519MLKEM768],
        ..aws_lc_rs::default_provider()
    }
}

/// Installs [`provider`] for the process. Must run before the first `wss://`
/// connection; a second call leaves the first provider in place.
pub fn install() {
    let _ = provider().install_default();
}

/// Names the cause when a relay's TLS endpoint refuses the only key
/// exchange this client offers; `None` for any other failure.
pub fn no_post_quantum_group(host: &str, error: &WsError) -> Option<String> {
    let WsError::Io(error) = error else {
        return None;
    };
    let refused = error
        .get_ref()
        .and_then(|inner| inner.downcast_ref::<rustls::Error>())
        .is_some_and(|tls| {
            matches!(
                tls,
                rustls::Error::AlertReceived(AlertDescription::HandshakeFailure)
                    | rustls::Error::AlertReceived(AlertDescription::InsufficientSecurity)
            )
        });
    refused.then(|| {
        format!(
            "relay {host} does not offer post-quantum TLS (X25519MLKEM768); its TLS proxy must support it, see docs/host-a-relay.md"
        )
    })
}

#[cfg(test)]
mod tests {
    use std::io;

    use rustls::NamedGroup;

    use super::*;

    fn tls_error(error: rustls::Error) -> WsError {
        WsError::Io(io::Error::new(io::ErrorKind::InvalidData, error))
    }

    #[test]
    fn only_the_hybrid_post_quantum_group_is_offered() {
        let groups: Vec<NamedGroup> = provider().kx_groups.iter().map(|g| g.name()).collect();
        assert_eq!(groups, [NamedGroup::X25519MLKEM768]);
    }

    #[test]
    fn a_handshake_refusal_is_reported_as_missing_post_quantum_tls() {
        let message = no_post_quantum_group(
            "relay.example.com",
            &tls_error(rustls::Error::AlertReceived(
                AlertDescription::HandshakeFailure,
            )),
        )
        .unwrap();
        assert!(message.contains("relay.example.com does not offer post-quantum TLS"));
        assert!(message.contains("docs/host-a-relay.md"));
    }

    #[test]
    fn other_connection_failures_keep_their_own_error() {
        let refused = WsError::Io(io::Error::from(io::ErrorKind::ConnectionRefused));
        assert_eq!(no_post_quantum_group("relay", &refused), None);
        let bad_certificate = tls_error(rustls::Error::InvalidCertificate(
            rustls::CertificateError::Expired,
        ));
        assert_eq!(no_post_quantum_group("relay", &bad_certificate), None);
    }
}

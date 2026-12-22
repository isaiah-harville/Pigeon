// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! TLS to relays. Message content never depends on it, but the relay
//! connection carries metadata, so the key exchange is the hybrid
//! `X25519MLKEM768` group and nothing else: client TLS stacks offer no
//! ML-KEM-only group, and a classical group is not a fallback (ADR 0002). The
//! group exists only in TLS 1.3, so TLS 1.2 is not built in. A relay whose
//! TLS endpoint cannot negotiate it is refused.
//!
//! A relay's certificate must chain to a WebPKI root or to an extra root the
//! host configured, such as a self-hoster's private CA. Extra roots are added
//! to WebPKI, never in its place, and never change the key exchange.

use std::io::Read;
use std::path::Path;
use std::sync::Arc;

use rustls::crypto::{aws_lc_rs, CryptoProvider};
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::CertificateDer;
pub use rustls::ClientConfig;
use rustls::{AlertDescription, RootCertStore};
use tokio_tungstenite::tungstenite::Error as WsError;

const MAX_CA_FILE_BYTES: u64 = 1 << 20;

/// The roots a relay's certificate may chain to.
#[derive(Debug, Clone, Default)]
pub enum TlsRoots {
    #[default]
    WebPki,
    WebPkiPlus(Vec<CertificateDer<'static>>),
}

impl TlsRoots {
    /// WebPKI plus every certificate in the PEM file at `path`. The file must
    /// hold at least one certificate, and each must parse as a root.
    pub fn with_pem_file(path: &Path) -> Result<Self, String> {
        let pem = read_ca_file(path)?;
        let extra = parse_roots(&pem).map_err(|problem| {
            format!(
                "relay CA file {}: {problem}. Pass the CA's root certificate in PEM form, the block that starts with -----BEGIN CERTIFICATE-----",
                path.display()
            )
        })?;
        Ok(Self::WebPkiPlus(extra))
    }
}

/// The rustls provider every `wss://` connection uses.
pub fn provider() -> CryptoProvider {
    CryptoProvider {
        kx_groups: vec![aws_lc_rs::kx_group::X25519MLKEM768],
        ..aws_lc_rs::default_provider()
    }
}

/// The TLS configuration for relay connections: [`provider`] and `roots`.
pub fn client_config(roots: &TlsRoots) -> Result<Arc<ClientConfig>, String> {
    let extra = match roots {
        TlsRoots::WebPki => &[][..],
        TlsRoots::WebPkiPlus(extra) => extra.as_slice(),
    };
    let config = ClientConfig::builder_with_provider(Arc::new(provider()))
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(|error| format!("relay TLS configuration: {error}"))?
        .with_root_certificates(root_store(extra)?)
        .with_no_client_auth();
    Ok(Arc::new(config))
}

fn read_ca_file(path: &Path) -> Result<Vec<u8>, String> {
    let unreadable =
        |error: std::io::Error| format!("cannot read relay CA file {}: {error}", path.display());
    let mut pem = Vec::new();
    std::fs::File::open(path)
        .map_err(unreadable)?
        .take(MAX_CA_FILE_BYTES + 1)
        .read_to_end(&mut pem)
        .map_err(unreadable)?;
    if pem.len() as u64 > MAX_CA_FILE_BYTES {
        return Err(format!(
            "relay CA file {} is larger than 1 MiB; pass only the CA's root certificate",
            path.display()
        ));
    }
    Ok(pem)
}

fn parse_roots(pem: &[u8]) -> Result<Vec<CertificateDer<'static>>, String> {
    let roots = CertificateDer::pem_slice_iter(pem)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| format!("it is not valid PEM ({error})"))?;
    if roots.is_empty() {
        return Err("it holds no certificate".into());
    }
    root_store(&roots)?;
    Ok(roots)
}

fn root_store(extra: &[CertificateDer<'_>]) -> Result<RootCertStore, String> {
    let mut store = RootCertStore {
        roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
    };
    for (index, root) in extra.iter().enumerate() {
        store.add(root.clone()).map_err(|error| {
            format!(
                "certificate {} is not a usable root certificate ({error})",
                index + 1
            )
        })?;
    }
    Ok(store)
}

/// Names the cause when a relay's TLS endpoint refuses the only key
/// exchange this client offers; `None` for any other failure.
pub fn no_post_quantum_group(host: &str, error: &WsError) -> Option<String> {
    let WsError::Io(error) = error else {
        return None;
    };
    if closed_during_handshake(error) {
        return Some(format!(
            "relay {host} closed the TLS handshake; it probably does not offer post-quantum TLS (X25519MLKEM768), see docs/host-a-relay.md"
        ));
    }
    let refused = error
        .get_ref()
        .and_then(|inner| inner.downcast_ref::<rustls::Error>())
        .is_some_and(|tls| {
            matches!(
                tls,
                rustls::Error::AlertReceived(AlertDescription::HandshakeFailure)
                    | rustls::Error::AlertReceived(AlertDescription::InsufficientSecurity)
                    | rustls::Error::AlertReceived(AlertDescription::ProtocolVersion)
            )
        });
    refused.then(|| {
        format!(
            "relay {host} does not offer post-quantum TLS (X25519MLKEM768); its TLS proxy must support it, see docs/host-a-relay.md"
        )
    })
}

/// A classical-only endpoint hangs up instead of sending an alert, and
/// tokio-rustls reports a peer that closes mid-handshake with exactly this
/// error. An end of stream after the handshake carries another message.
fn closed_during_handshake(error: &std::io::Error) -> bool {
    error.kind() == std::io::ErrorKind::UnexpectedEof && error.to_string() == "tls handshake eof"
}

#[cfg(test)]
mod tests {
    use std::io::{self, Write};

    use rustls::NamedGroup;

    use super::*;

    const TEST_ROOT: &str = "-----BEGIN CERTIFICATE-----
MIIBQTCB6KADAgECAgkAjskwP4zH1XYwCgYIKoZIzj0EAwIwGzEZMBcGA1UEAwwQ
UGlnZW9uIHRlc3Qgcm9vdDAgFw0yNjEyMDQxNDA1MzRaGA8yMTI2MTExMDE0MDUz
NFowGzEZMBcGA1UEAwwQUGlnZW9uIHRlc3Qgcm9vdDBZMBMGByqGSM49AgEGCCqG
SM49AwEHA0IABDvo0Ox2ZRmsAGkfHX7Q8MVAnTVl/kOlZpJ3/qhPHd++duklCOAV
L+Z6g9wtVgfknfuzuMxK7pZFlwDcLQWIEDajEzARMA8GA1UdEwEB/wQFMAMBAf8w
CgYIKoZIzj0EAwIDSAAwRQIgdt6Zi/71B1dbrO2N2kOXHQ6kb6OK8xdeF3SnsWcG
OfICIQCIVgE80PHIQzDGlqrF5o1ljhwbvBWYsDVFPODQqvt8qg==
-----END CERTIFICATE-----
";

    fn tls_error(error: rustls::Error) -> WsError {
        WsError::Io(io::Error::new(io::ErrorKind::InvalidData, error))
    }

    fn ca_file(contents: &str) -> tempfile::NamedTempFile {
        let mut file = tempfile::NamedTempFile::new().unwrap();
        file.write_all(contents.as_bytes()).unwrap();
        file
    }

    fn offered_groups(roots: &TlsRoots) -> Vec<NamedGroup> {
        client_config(roots)
            .unwrap()
            .crypto_provider()
            .kx_groups
            .iter()
            .map(|group| group.name())
            .collect()
    }

    #[test]
    fn only_the_hybrid_post_quantum_group_is_offered() {
        assert_eq!(
            offered_groups(&TlsRoots::WebPki),
            [NamedGroup::X25519MLKEM768]
        );
    }

    #[test]
    fn extra_roots_keep_the_hybrid_post_quantum_group_as_the_only_offer() {
        let file = ca_file(TEST_ROOT);
        let roots = TlsRoots::with_pem_file(file.path()).unwrap();
        assert_eq!(offered_groups(&roots), [NamedGroup::X25519MLKEM768]);
    }

    #[test]
    fn extra_roots_are_added_to_webpki_not_in_its_place() {
        let file = ca_file(TEST_ROOT);
        let TlsRoots::WebPkiPlus(extra) = TlsRoots::with_pem_file(file.path()).unwrap() else {
            panic!("a PEM file yields extra roots");
        };
        assert_eq!(extra.len(), 1);
        assert_eq!(
            root_store(&extra).unwrap().len(),
            webpki_roots::TLS_SERVER_ROOTS.len() + 1
        );
    }

    #[test]
    fn a_malformed_pem_names_the_file_and_the_fix() {
        let file = ca_file("-----BEGIN CERTIFICATE-----\nnot base64!\n-----END CERTIFICATE-----\n");
        let error = TlsRoots::with_pem_file(file.path()).unwrap_err();
        assert!(
            error.contains(&file.path().display().to_string()),
            "{error}"
        );
        assert!(error.contains("not valid PEM"), "{error}");
        assert!(error.contains("-----BEGIN CERTIFICATE-----"), "{error}");
    }

    #[test]
    fn a_pem_block_that_is_not_a_certificate_is_refused() {
        let file = ca_file("-----BEGIN CERTIFICATE-----\naGVsbG8=\n-----END CERTIFICATE-----\n");
        let error = TlsRoots::with_pem_file(file.path()).unwrap_err();
        assert!(
            error.contains("certificate 1 is not a usable root certificate"),
            "{error}"
        );
    }

    #[test]
    fn a_pem_file_without_a_certificate_is_refused() {
        for contents in [
            "",
            "-----BEGIN PUBLIC KEY-----\naGVsbG8=\n-----END PUBLIC KEY-----\n",
        ] {
            let file = ca_file(contents);
            let error = TlsRoots::with_pem_file(file.path()).unwrap_err();
            assert!(error.contains("holds no certificate"), "{error}");
        }
    }

    #[test]
    fn a_missing_ca_file_names_the_path() {
        let error = TlsRoots::with_pem_file(Path::new("/nonexistent/relay-ca.pem")).unwrap_err();
        assert!(
            error.contains("cannot read relay CA file /nonexistent/relay-ca.pem"),
            "{error}"
        );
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
    fn a_relay_without_tls_1_3_is_reported_as_missing_post_quantum_tls() {
        let message = no_post_quantum_group(
            "relay.example.com",
            &tls_error(rustls::Error::AlertReceived(
                AlertDescription::ProtocolVersion,
            )),
        )
        .unwrap();
        assert!(message.contains("relay.example.com does not offer post-quantum TLS"));
    }

    #[test]
    fn a_handshake_closed_without_an_alert_is_reported_as_likely_missing_post_quantum_tls() {
        let eof = WsError::Io(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            "tls handshake eof",
        ));
        let message = no_post_quantum_group("relay.example.com", &eof).unwrap();
        assert!(message.contains("relay.example.com closed the TLS handshake"));
        assert!(message.contains("probably does not offer post-quantum TLS (X25519MLKEM768)"));
        assert!(message.contains("docs/host-a-relay.md"));
    }

    #[test]
    fn an_end_of_stream_after_the_handshake_keeps_its_own_error() {
        let eof = WsError::Io(io::Error::from(io::ErrorKind::UnexpectedEof));
        assert_eq!(no_post_quantum_group("relay", &eof), None);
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

// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Certificates the system verifies, beside roots the host configured. The
//! system refuses some that rustls accepts, such as a private CA's with a
//! lifetime over 825 days, so a configured root is checked by rustls first.

use std::sync::Arc;

use rustls::client::WebPkiServerVerifier;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::CryptoProvider;
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{DigitallySignedStruct, Error, RootCertStore, SignatureScheme};
use rustls_platform_verifier::Verifier;

/// The system's verifier, which `configured` roots add to.
pub(super) fn verifier(
    configured: &[CertificateDer<'_>],
    provider: &Arc<CryptoProvider>,
) -> Result<Arc<dyn ServerCertVerifier>, String> {
    let system = Verifier::new(provider.clone())
        .map_err(|error| format!("the system's certificate verifier: {error}"))?;
    if configured.is_empty() {
        return Ok(Arc::new(system));
    }
    let mut roots = RootCertStore::empty();
    super::add_roots(&mut roots, configured)?;
    let configured = WebPkiServerVerifier::builder_with_provider(roots.into(), provider.clone())
        .build()
        .map_err(|error| format!("the configured roots' verifier: {error}"))?;
    Ok(Arc::new(ConfiguredThenSystem { configured, system }))
}

/// Accepts a certificate that either verifier accepts.
#[derive(Debug)]
struct ConfiguredThenSystem {
    configured: Arc<WebPkiServerVerifier>,
    system: Verifier,
}

impl ServerCertVerifier for ConfiguredThenSystem {
    fn verify_server_cert(
        &self,
        leaf: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        name: &ServerName<'_>,
        ocsp: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, Error> {
        self.configured
            .verify_server_cert(leaf, intermediates, name, ocsp, now)
            .or_else(|_| {
                self.system
                    .verify_server_cert(leaf, intermediates, name, ocsp, now)
            })
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        leaf: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        self.configured
            .verify_tls12_signature(message, leaf, signature)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        leaf: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        self.configured
            .verify_tls13_signature(message, leaf, signature)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.configured.supported_verify_schemes()
    }
}

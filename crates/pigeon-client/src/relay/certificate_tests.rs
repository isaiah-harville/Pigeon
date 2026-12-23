// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Which relay certificates a client accepts, against a relay behind TLS on a
//! loopback socket. Each test runs once with every kind of roots this build
//! has, so the bundled roots and the system's meet the same rules.

use std::path::Path;
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, SystemTime};

use rcgen::{BasicConstraints, CertificateParams, ExtendedKeyUsagePurpose, IsCa, Issuer, KeyPair};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{SupportedKxGroup, aws_lc_rs};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName, UnixTime};
use rustls::{ClientConfig, DigitallySignedStruct, ServerConfig, SignatureScheme};

use super::test_relay::{TestRelay, eventually};
use super::*;
use crate::tls::{self, CERTIFICATE_REFUSED, TlsRoots};
use crate::vault::{TEST_COST, Vault};

/// Accepts any certificate, once the test lets it finish. It stands in for a
/// system verifier that waits for a download.
#[derive(Debug)]
struct SlowVerifier {
    started: Arc<Notify>,
    finish: Mutex<mpsc::Receiver<()>>,
}

impl ServerCertVerifier for SlowVerifier {
    fn verify_server_cert(
        &self,
        _: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        self.started.notify_one();
        let finish = self.finish.lock().unwrap();
        finish
            .recv_timeout(Duration::from_secs(10))
            .map(|()| ServerCertVerified::assertion())
            .map_err(|_| rustls::Error::General("nothing else ran meanwhile".into()))
    }

    fn verify_tls12_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        unreachable!("clients offer TLS 1.3 only")
    }

    fn verify_tls13_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        Ok(HandshakeSignatureValid::assertion())
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        tls::provider()
            .signature_verification_algorithms
            .supported_schemes()
    }
}

const DAY: Duration = Duration::from_secs(24 * 60 * 60);

struct PrivateCa {
    params: CertificateParams,
    key: KeyPair,
    pem: tempfile::NamedTempFile,
}

struct Leaf {
    name: &'static str,
    issued: SystemTime,
    expires: SystemTime,
    groups: Vec<&'static dyn SupportedKxGroup>,
}

impl Default for Leaf {
    fn default() -> Self {
        Self {
            name: "localhost",
            issued: SystemTime::now() - DAY,
            expires: SystemTime::now() + DAY,
            groups: tls::provider().kx_groups,
        }
    }
}

impl PrivateCa {
    fn new() -> Self {
        let mut params = CertificateParams::new(Vec::<String>::new()).unwrap();
        params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        params.not_before = (SystemTime::now() - 30 * DAY).into();
        params.not_after = (SystemTime::now() + 30 * DAY).into();
        let key = KeyPair::generate().unwrap();
        let pem = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(pem.path(), params.self_signed(&key).unwrap().pem()).unwrap();
        Self { params, key, pem }
    }

    async fn relay(&self, leaf: Leaf) -> TestRelay {
        let mut params = CertificateParams::new(vec![leaf.name.into()]).unwrap();
        params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
        params.not_before = leaf.issued.into();
        params.not_after = leaf.expires.into();
        let key = KeyPair::generate().unwrap();
        let issuer = Issuer::from_params(&self.params, &self.key);
        let certificate = params.signed_by(&key, &issuer).unwrap();
        let provider = rustls::crypto::CryptoProvider {
            kx_groups: leaf.groups,
            ..aws_lc_rs::default_provider()
        };
        let tls = ServerConfig::builder_with_provider(Arc::new(provider))
            .with_protocol_versions(&[&rustls::version::TLS13])
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(
                vec![certificate.der().clone()],
                PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key.serialize_der())),
            )
            .unwrap();
        TestRelay::start_tls(tls).await
    }
}

/// Every kind of roots this build has, alone.
fn public_roots() -> Vec<TlsRoots> {
    vec![
        TlsRoots::WebPki,
        #[cfg(all(feature = "system-trust", target_vendor = "apple"))]
        TlsRoots::System(Vec::new()),
    ]
}

/// Every kind of roots this build has, with those in a PEM file.
fn roots_with(pem: &Path) -> Vec<TlsRoots> {
    vec![
        TlsRoots::with_pem_file(pem).unwrap(),
        #[cfg(all(feature = "system-trust", target_vendor = "apple"))]
        TlsRoots::system_with_pem_file(pem).unwrap(),
    ]
}

async fn refusal(relay: &TestRelay, roots: &TlsRoots) -> String {
    let tls = tls::client_config(roots).unwrap();
    match probe(&relay.url, &tls).await {
        Err(LinkError::Failed(why)) => why,
        other => panic!("{roots:?}: expected a refused connection, got {other:?}"),
    }
}

#[tokio::test]
async fn a_root_nobody_trusts_is_refused() {
    let relay = PrivateCa::new().relay(Leaf::default()).await;
    for roots in public_roots() {
        let why = refusal(&relay, &roots).await;
        assert!(why.starts_with(CERTIFICATE_REFUSED), "{roots:?}: {why}");
    }
}

#[tokio::test]
async fn a_root_from_a_pem_file_is_trusted() {
    let ca = PrivateCa::new();
    let relay = ca.relay(Leaf::default()).await;
    for roots in roots_with(ca.pem.path()) {
        let tls = tls::client_config(&roots).unwrap();
        let found = probe(&relay.url, &tls).await;
        assert_eq!(found.unwrap().protocol, 6, "{roots:?}");
    }
}

#[tokio::test]
async fn a_configured_root_may_sign_for_longer_than_a_public_one() {
    let ca = PrivateCa::new();
    let relay = ca
        .relay(Leaf {
            expires: SystemTime::now() + 3650 * DAY,
            ..Leaf::default()
        })
        .await;
    for roots in roots_with(ca.pem.path()) {
        let tls = tls::client_config(&roots).unwrap();
        let found = probe(&relay.url, &tls).await;
        assert_eq!(found.unwrap().protocol, 6, "{roots:?}");
    }
}

#[tokio::test]
async fn a_certificate_for_another_host_is_refused() {
    let ca = PrivateCa::new();
    let relay = ca
        .relay(Leaf {
            name: "relay.example.com",
            ..Leaf::default()
        })
        .await;
    for roots in roots_with(ca.pem.path()) {
        let why = refusal(&relay, &roots).await;
        assert!(why.starts_with(CERTIFICATE_REFUSED), "{roots:?}: {why}");
    }
}

#[tokio::test]
async fn an_expired_certificate_is_refused() {
    let ca = PrivateCa::new();
    let relay = ca
        .relay(Leaf {
            issued: SystemTime::now() - 3 * DAY,
            expires: SystemTime::now() - 2 * DAY,
            ..Leaf::default()
        })
        .await;
    for roots in roots_with(ca.pem.path()) {
        let why = refusal(&relay, &roots).await;
        assert!(why.starts_with(CERTIFICATE_REFUSED), "{roots:?}: {why}");
    }
}

#[tokio::test]
async fn a_relay_without_the_hybrid_group_is_refused_whatever_its_certificate() {
    let ca = PrivateCa::new();
    let relay = ca
        .relay(Leaf {
            groups: vec![aws_lc_rs::kx_group::X25519, aws_lc_rs::kx_group::SECP256R1],
            ..Leaf::default()
        })
        .await;
    for roots in roots_with(ca.pem.path()) {
        let why = refusal(&relay, &roots).await;
        assert!(why.contains("X25519MLKEM768"), "{roots:?}: {why}");
        assert!(!why.starts_with(CERTIFICATE_REFUSED), "{roots:?}: {why}");
    }
}

#[tokio::test]
async fn a_relay_state_tells_a_refused_certificate_from_no_relay() {
    let refused = PrivateCa::new().relay(Leaf::default()).await.url;
    let down = "wss://127.0.0.1:1/ws".to_owned();
    for roots in public_roots() {
        let dir = tempfile::tempdir().unwrap();
        let vault = Vault::create(dir.path(), "pw", TEST_COST).unwrap();
        let relays = vec![refused.clone(), down.clone()];
        let client = Client::create(Arc::new(vault), "Bob", relays).unwrap();
        let hub = Hub::new(
            Arc::new(Mutex::new(client)),
            Updates::default(),
            tls::client_config(&roots).unwrap(),
        );
        let certificate_refused = |url: &str| match hub.relay_states().get(url) {
            Some(RelayState::Offline { reason }) => Some(reason.starts_with(CERTIFICATE_REFUSED)),
            _ => None,
        };
        hub.start(true);
        eventually("both relays were tried", || {
            certificate_refused(&refused) == Some(true) && certificate_refused(&down) == Some(false)
        })
        .await;
        hub.stop().await;
    }
}

#[tokio::test]
async fn a_slow_certificate_check_holds_up_no_other_relay() {
    let slow = PrivateCa::new().relay(Leaf::default()).await;
    let other = TestRelay::start().await;
    let started = Arc::new(Notify::new());
    let (finish, finished) = mpsc::channel();
    let slow_tls = ClientConfig::builder_with_provider(Arc::new(tls::provider()))
        .with_protocol_versions(&[&rustls::version::TLS13])
        .unwrap()
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(SlowVerifier {
            started: started.clone(),
            finish: Mutex::new(finished),
        }))
        .with_no_client_auth();
    let slow_tls = Arc::new(slow_tls);
    let plain_tls = tls::client_config(&TlsRoots::WebPki).unwrap();

    let (slow, other) = tokio::join!(probe(&slow.url, &slow_tls), async {
        started.notified().await;
        let found = probe(&other.url, &plain_tls).await;
        finish.send(()).unwrap();
        found
    });
    assert_eq!(other.unwrap().protocol, 6);
    assert_eq!(slow.unwrap().protocol, 6);
}

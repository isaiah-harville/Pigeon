// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! ML-DSA-65 keys and signatures: every key the relay verifies and the
//! coordinator key it signs with. Bytes are parsed once, where they enter the
//! relay, so a wrong-length key or signature never reaches a verifier. A
//! 32-byte Ed25519 key is just a wrong length. Signatures use the empty ML-DSA
//! context; each signed transcript starts with its own domain string, matching
//! `pigeon-core`.

use core::fmt;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use ml_dsa::{EncodedSignature, EncodedVerifyingKey, Keypair, MlDsa65};
use sha2::{Digest, Sha256};

pub const PUBLIC_KEY_BYTES: usize = 1952;
pub const SIGNATURE_BYTES: usize = 3309;
pub const SEED_BYTES: usize = 32;

const CONTEXT: &[u8] = b"";

/// An ML-DSA-65 public key (FIPS 204 `pkEncode`).
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct PublicKey([u8; PUBLIC_KEY_BYTES]);

impl PublicKey {
    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        bytes.try_into().ok().map(Self)
    }

    pub fn from_hex(encoded: &str) -> Option<Self> {
        if encoded.len() != PUBLIC_KEY_BYTES * 2 {
            return None;
        }
        Self::from_bytes(&hex::decode(encoded).ok()?)
    }

    pub fn as_bytes(&self) -> &[u8; PUBLIC_KEY_BYTES] {
        &self.0
    }

    pub fn digest(&self) -> KeyDigest {
        KeyDigest(Sha256::digest(self.0).into())
    }

    pub fn verify(&self, message: &[u8], signature: &Signature) -> bool {
        let key =
            ml_dsa::VerifyingKey::<MlDsa65>::decode(&EncodedVerifyingKey::<MlDsa65>::from(self.0));
        ml_dsa::Signature::<MlDsa65>::decode(&EncodedSignature::<MlDsa65>::from(signature.0))
            .is_some_and(|signature| key.verify_with_context(message, CONTEXT, &signature))
    }
}

impl fmt::Debug for PublicKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "PublicKey({}…)", hex::encode(&self.0[..4]))
    }
}

/// The SHA-256 of a public key, which stands in for it in memory: 32 bytes
/// instead of 1,952.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct KeyDigest([u8; 32]);

impl KeyDigest {
    pub fn is_of(&self, key: &PublicKey) -> bool {
        *self == key.digest()
    }
}

/// An ML-DSA-65 signature (FIPS 204 `sigEncode`).
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Signature([u8; SIGNATURE_BYTES]);

impl Signature {
    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        bytes.try_into().ok().map(Self)
    }

    pub fn from_base64(encoded: &str) -> Option<Self> {
        if encoded.len() != SIGNATURE_BYTES.div_ceil(3) * 4 {
            return None;
        }
        Self::from_bytes(&B64.decode(encoded).ok()?)
    }

    pub fn as_bytes(&self) -> &[u8; SIGNATURE_BYTES] {
        &self.0
    }
}

impl fmt::Debug for Signature {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("Signature(..)")
    }
}

/// The coordinator's ML-DSA-65 signing key, rebuilt from its 32-byte FIPS 204
/// seed `ξ`.
pub struct SigningKey(ml_dsa::SigningKey<MlDsa65>);

impl SigningKey {
    pub fn from_seed(seed: &[u8; SEED_BYTES]) -> Self {
        Self(ml_dsa::SigningKey::from_seed(&(*seed).into()))
    }

    pub fn public_key(&self) -> PublicKey {
        PublicKey(self.0.verifying_key().encode().into())
    }

    /// Deterministic ML-DSA (FIPS 204 Algorithm 2 with `rnd` = 0), empty
    /// context, as `pigeon-core` signs.
    pub fn sign(&self, message: &[u8]) -> Signature {
        let signature = self
            .0
            .expanded_key()
            .sign_deterministic(message, CONTEXT)
            .expect("the empty context is within ML-DSA's 255-byte limit");
        Signature(signature.encode().into())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A syntactically valid key for store tests that never verify.
    pub(crate) fn test_key(fill: u8) -> PublicKey {
        PublicKey([fill; PUBLIC_KEY_BYTES])
    }

    pub(crate) fn encode_signature(signature: &Signature) -> String {
        B64.encode(signature.as_bytes())
    }

    #[test]
    fn signature_verifies_under_its_key_and_message_only() {
        let signer = SigningKey::from_seed(&[1; 32]);
        let other = SigningKey::from_seed(&[2; 32]);
        let signature = signer.sign(b"pigeon.test.v1 message");
        assert!(
            signer
                .public_key()
                .verify(b"pigeon.test.v1 message", &signature)
        );
        assert!(
            !other
                .public_key()
                .verify(b"pigeon.test.v1 message", &signature)
        );
        assert!(
            !signer
                .public_key()
                .verify(b"pigeon.test.v2 message", &signature)
        );
    }

    #[test]
    fn classical_and_truncated_encodings_are_refused_at_parse() {
        let signer = SigningKey::from_seed(&[1; 32]);
        let key = signer.public_key();
        let signature = signer.sign(b"message");
        assert_eq!(PublicKey::from_hex(&hex::encode(key.as_bytes())), Some(key));
        assert_eq!(PublicKey::from_hex(&hex::encode([7_u8; 32])), None);
        assert_eq!(
            PublicKey::from_hex(&hex::encode(&key.as_bytes()[..PUBLIC_KEY_BYTES - 1])),
            None
        );
        assert_eq!(
            Signature::from_base64(&encode_signature(&signature)),
            Some(signature)
        );
        assert_eq!(Signature::from_base64(&B64.encode([7_u8; 64])), None);
        assert_eq!(
            Signature::from_base64(&B64.encode(&signature.as_bytes()[..SIGNATURE_BYTES - 1])),
            None
        );
    }

    #[test]
    fn seed_determines_the_public_key() {
        assert_eq!(
            SigningKey::from_seed(&[3; 32]).public_key(),
            SigningKey::from_seed(&[3; 32]).public_key()
        );
        assert_ne!(
            SigningKey::from_seed(&[3; 32]).public_key(),
            SigningKey::from_seed(&[4; 32]).public_key()
        );
    }

    /// The relay's verification budget on one core. Run in release:
    /// `cargo test --release -p pigeon-relay verify_throughput -- --ignored --nocapture`.
    #[test]
    #[ignore = "timing; run in release"]
    fn verify_throughput_on_one_core_is_at_least_5000_per_second() {
        let signer = SigningKey::from_seed(&[5; 32]);
        let key = signer.public_key();
        let transcripts: Vec<Vec<u8>> = (0..64_u8)
            .map(|index| {
                let mut transcript = b"pigeon.relay.group.challenge.v2".to_vec();
                transcript.extend_from_slice(&[index; 96]);
                transcript
            })
            .collect();
        let signatures: Vec<Signature> = transcripts.iter().map(|t| signer.sign(t)).collect();
        let iterations = 20_000;
        let started = std::time::Instant::now();
        for index in 0..iterations {
            let slot = index % transcripts.len();
            assert!(
                std::hint::black_box(&key)
                    .verify(&transcripts[slot], std::hint::black_box(&signatures[slot]))
            );
        }
        let per_second = iterations as f64 / started.elapsed().as_secs_f64();
        println!("ML-DSA-65 verifications per second on one core: {per_second:.0}");
        assert!(per_second >= 5_000.0);
    }
}

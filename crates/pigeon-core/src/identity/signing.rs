//! ML-DSA-65 public keys, signatures, and in-core signing keys.
//!
//! Every non-MLS signature Pigeon makes uses these types: root identity,
//! group capability, group recovery, coordinator, and invite mailbox keys.
//! Bytes are parsed once, where they enter the core, so a wrong-length key or
//! signature cannot exist past that point. Signatures use the empty ML-DSA
//! context; each signed transcript starts with its own domain-separation
//! string instead.

use core::fmt;

use ml_dsa::{EncodedSignature, EncodedVerifyingKey, Keypair, MlDsa65};
use zeroize::Zeroizing;

use crate::error::Error;

pub const SIGNING_PUBLIC_KEY_BYTES: usize = 1952;
pub const SIGNATURE_BYTES: usize = 3309;
pub const SIGNING_SEED_BYTES: usize = 32;

const CONTEXT: &[u8] = b"";

/// An ML-DSA-65 public key (FIPS 204 `pkEncode`, 1,952 bytes).
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SigningPublicKey([u8; SIGNING_PUBLIC_KEY_BYTES]);

impl SigningPublicKey {
    /// Parses an encoded public key. Any other length is [`Error::InvalidKey`].
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, Error> {
        bytes.try_into().map(Self).map_err(|_| Error::InvalidKey)
    }

    pub fn as_bytes(&self) -> &[u8; SIGNING_PUBLIC_KEY_BYTES] {
        &self.0
    }

    pub fn as_slice(&self) -> &[u8] {
        &self.0
    }

    pub fn to_vec(&self) -> Vec<u8> {
        self.0.to_vec()
    }

    /// Verifies `signature` over `message` with the empty ML-DSA context.
    pub fn verify(&self, message: &[u8], signature: &Signature) -> Result<(), Error> {
        let encoded_key = EncodedVerifyingKey::<MlDsa65>::from(self.0);
        let key = ml_dsa::VerifyingKey::<MlDsa65>::decode(&encoded_key);
        let encoded_signature = EncodedSignature::<MlDsa65>::from(signature.0);
        let signature = ml_dsa::Signature::<MlDsa65>::decode(&encoded_signature)
            .ok_or(Error::InvalidSignature)?;
        if key.verify_with_context(message, CONTEXT, &signature) {
            Ok(())
        } else {
            Err(Error::InvalidSignature)
        }
    }
}

impl fmt::Debug for SigningPublicKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "SigningPublicKey({:02x}{:02x}{:02x}{:02x}…)",
            self.0[0], self.0[1], self.0[2], self.0[3]
        )
    }
}

impl AsRef<[u8]> for SigningPublicKey {
    fn as_ref(&self) -> &[u8] {
        &self.0
    }
}

impl TryFrom<&[u8]> for SigningPublicKey {
    type Error = Error;

    fn try_from(bytes: &[u8]) -> Result<Self, Error> {
        Self::from_bytes(bytes)
    }
}

impl PartialEq<[u8]> for SigningPublicKey {
    fn eq(&self, other: &[u8]) -> bool {
        self.0.as_slice() == other
    }
}

impl PartialEq<SigningPublicKey> for [u8] {
    fn eq(&self, other: &SigningPublicKey) -> bool {
        self == other.0.as_slice()
    }
}

impl PartialEq<SigningPublicKey> for &[u8] {
    fn eq(&self, other: &SigningPublicKey) -> bool {
        *self == other.0.as_slice()
    }
}

impl PartialEq<SigningPublicKey> for Vec<u8> {
    fn eq(&self, other: &SigningPublicKey) -> bool {
        self.as_slice() == other.0.as_slice()
    }
}

/// An ML-DSA-65 signature (FIPS 204 `sigEncode`, 3,309 bytes).
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Signature([u8; SIGNATURE_BYTES]);

impl Signature {
    /// Parses an encoded signature. Any other length is
    /// [`Error::InvalidSignature`].
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, Error> {
        bytes
            .try_into()
            .map(Self)
            .map_err(|_| Error::InvalidSignature)
    }

    pub fn as_bytes(&self) -> &[u8; SIGNATURE_BYTES] {
        &self.0
    }

    pub fn to_vec(&self) -> Vec<u8> {
        self.0.to_vec()
    }
}

impl fmt::Debug for Signature {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("Signature(..)")
    }
}

/// An ML-DSA-65 signing key held in process memory, rebuilt from its 32-byte
/// FIPS 204 seed `ξ`: invite mailbox keys and identities a host keeps outside a
/// platform keystore. Keychain-held app keys never take this form.
#[derive(Clone)]
pub struct SigningKeypair {
    key: ml_dsa::SigningKey<MlDsa65>,
}

impl SigningKeypair {
    pub fn generate() -> Result<Self, Error> {
        let mut seed = Zeroizing::new([0u8; SIGNING_SEED_BYTES]);
        getrandom::getrandom(seed.as_mut()).map_err(|_| Error::Entropy)?;
        Ok(Self::from_seed(&seed))
    }

    pub fn from_seed(seed: &[u8; SIGNING_SEED_BYTES]) -> Self {
        Self {
            key: ml_dsa::SigningKey::from_seed(&(*seed).into()),
        }
    }

    pub fn seed(&self) -> Zeroizing<[u8; SIGNING_SEED_BYTES]> {
        Zeroizing::new(self.key.to_seed().into())
    }

    pub fn public_key(&self) -> SigningPublicKey {
        SigningPublicKey(self.key.verifying_key().encode().into())
    }

    /// Deterministic ML-DSA (FIPS 204 Algorithm 2 with `rnd` = 0), empty
    /// context.
    pub fn sign(&self, message: &[u8]) -> Signature {
        let signature = self
            .key
            .expanded_key()
            .sign_deterministic(message, CONTEXT)
            .expect("the empty context is within ML-DSA's 255-byte limit");
        Signature(signature.encode().into())
    }

    /// Answers a relay mailbox challenge; see [`super::mailbox_challenge_transcript`].
    pub fn sign_mailbox_challenge(&self, nonce: &[u8; 32]) -> Signature {
        self.sign(&super::mailbox_challenge_transcript(nonce))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signature_verifies_under_its_key_and_not_another() {
        let signer = SigningKeypair::from_seed(&[1; 32]);
        let other = SigningKeypair::from_seed(&[2; 32]);
        let signature = signer.sign(b"pigeon.test.v1 message");
        assert!(
            signer
                .public_key()
                .verify(b"pigeon.test.v1 message", &signature)
                .is_ok()
        );
        assert!(matches!(
            other
                .public_key()
                .verify(b"pigeon.test.v1 message", &signature),
            Err(Error::InvalidSignature)
        ));
        assert!(matches!(
            signer
                .public_key()
                .verify(b"pigeon.test.v1 messagE", &signature),
            Err(Error::InvalidSignature)
        ));
    }

    #[test]
    fn wrong_length_keys_and_signatures_are_refused_at_parse() {
        let signer = SigningKeypair::from_seed(&[3; 32]);
        let key = signer.public_key().to_vec();
        let signature = signer.sign(b"m").to_vec();
        assert!(matches!(
            SigningPublicKey::from_bytes(&key[..SIGNING_PUBLIC_KEY_BYTES - 1]),
            Err(Error::InvalidKey)
        ));
        assert!(matches!(
            SigningPublicKey::from_bytes(&[0; 32]),
            Err(Error::InvalidKey)
        ));
        let mut long_key = key.clone();
        long_key.push(0);
        assert!(matches!(
            SigningPublicKey::from_bytes(&long_key),
            Err(Error::InvalidKey)
        ));
        assert!(matches!(
            Signature::from_bytes(&signature[..SIGNATURE_BYTES - 1]),
            Err(Error::InvalidSignature)
        ));
        assert!(matches!(
            Signature::from_bytes(&[0; 64]),
            Err(Error::InvalidSignature)
        ));
        assert_eq!(
            SigningPublicKey::from_bytes(&key).unwrap(),
            signer.public_key()
        );
    }

    #[test]
    fn seed_round_trip_reproduces_the_key() {
        let signer = SigningKeypair::generate().unwrap();
        let restored = SigningKeypair::from_seed(&signer.seed());
        assert_eq!(restored.public_key(), signer.public_key());
    }

    #[test]
    fn malformed_signature_encoding_is_rejected() {
        let signer = SigningKeypair::from_seed(&[4; 32]);
        let mut bytes = *signer.sign(b"m").as_bytes();
        bytes[SIGNATURE_BYTES - 1] = 0xff;
        let tampered = Signature::from_bytes(&bytes).unwrap();
        assert!(matches!(
            signer.public_key().verify(b"m", &tampered),
            Err(Error::InvalidSignature)
        ));
    }
}

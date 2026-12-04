//! The long-term ML-DSA-65 identity and the binding that ties it to an Olm
//! Curve25519 identity key.
//!
//! Verifying the ML-DSA identity through the in-person safety-number
//! comparison also authenticates the Curve25519 key the transport uses.

use vodozemac::Curve25519PublicKey;

use super::signing::{SIGNING_SEED_BYTES, Signature, SigningKeypair, SigningPublicKey};
use crate::error::Error;

/// Domain-separation prefix for the identity binding signature.
const BINDING_CONTEXT: &[u8] = b"Pigeon.IdentityBinding.v1";
/// Domain-separation prefix for prekey signatures. The signed message also
/// covers the one-time flag so an attacker cannot downgrade a one-time prekey
/// (replay-defended) to the fallback or vice versa.
const PREKEY_CONTEXT: &[u8] = b"Pigeon.Prekey.v1";

pub(crate) fn binding_message(curve_identity_key: &[u8; 32]) -> Vec<u8> {
    let mut message = BINDING_CONTEXT.to_vec();
    message.extend_from_slice(curve_identity_key);
    message
}

pub(crate) fn prekey_message(one_time: bool, key: &[u8; 32]) -> Vec<u8> {
    let mut message = PREKEY_CONTEXT.to_vec();
    message.push(one_time as u8);
    message.extend_from_slice(key);
    message
}

pub(crate) fn verify_prekey_signature(
    identity_key: &SigningPublicKey,
    one_time: bool,
    key: &[u8; 32],
    signature: &Signature,
) -> Result<(), Error> {
    identity_key.verify(&prekey_message(one_time, key), signature)
}

/// A device's long-term ML-DSA-65 identity key pair — the root of trust and
/// the seed of its safety number. Persisted (encrypted) by the host app; never
/// synced to iCloud/backups. Held separately from the Olm account so Olm key
/// churn never changes the identity.
pub struct IdentityKeypair {
    signing: SigningKeypair,
}

impl IdentityKeypair {
    /// Generates a fresh identity from OS entropy.
    pub fn generate() -> Result<Self, Error> {
        Ok(Self {
            signing: SigningKeypair::generate()?,
        })
    }

    /// Reconstructs an identity from its 32-byte FIPS 204 seed (e.g. loaded
    /// from the host app's encrypted store / Keychain). The caller keeps
    /// ownership of `seed` and must wipe it.
    pub fn from_seed(seed: &[u8; SIGNING_SEED_BYTES]) -> Self {
        Self {
            signing: SigningKeypair::from_seed(seed),
        }
    }

    /// The 32-byte private seed, for the host app to persist securely. The
    /// returned buffer zeroizes on drop; treat it as secret.
    pub fn seed(&self) -> zeroize::Zeroizing<[u8; SIGNING_SEED_BYTES]> {
        self.signing.seed()
    }

    /// The ML-DSA-65 public identity key (the safety-number root).
    pub fn public_key(&self) -> SigningPublicKey {
        self.signing.public_key()
    }

    pub(crate) fn sign_binding(&self, curve_identity_key: &[u8; 32]) -> Signature {
        self.signing.sign(&binding_message(curve_identity_key))
    }

    pub(crate) fn sign_prekey(&self, one_time: bool, key: &[u8; 32]) -> Signature {
        self.signing.sign(&prekey_message(one_time, key))
    }
}

/// The public, shareable identity of a device: its ML-DSA-65 identity key, its
/// Olm Curve25519 identity key, and the identity key's signature over the
/// Curve25519 key. Exchanged in person via QR (the safety-number comparison)
/// and carried in an [`crate::Initiation`] so a responder can authenticate it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IdentityBundle {
    /// ML-DSA-65 identity public key. Root of trust / safety number.
    pub identity_key: SigningPublicKey,
    /// Olm Curve25519 identity public key (32 bytes) the session uses.
    pub curve_identity_key: [u8; 32],
    /// ML-DSA-65 signature by `identity_key` over `curve_identity_key`.
    pub binding_signature: Signature,
}

impl IdentityBundle {
    /// Verifies the Curve25519 identity key is genuinely bound to the ML-DSA
    /// identity key. Must hold before a session derived from this bundle is
    /// trusted.
    pub fn verify(&self) -> Result<(), Error> {
        self.identity_key.verify(
            &binding_message(&self.curve_identity_key),
            &self.binding_signature,
        )
    }

    /// The Curve25519 identity key as a vodozemac key (used for Olm session
    /// creation). Infallible: any 32 bytes are a valid X25519 public key.
    pub(crate) fn curve25519(&self) -> Curve25519PublicKey {
        Curve25519PublicKey::from_bytes(self.curve_identity_key)
    }
}

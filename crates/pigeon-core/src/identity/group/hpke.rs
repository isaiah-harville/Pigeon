//! One-shot encryption to an invite mailbox: RFC 9180 HPKE base mode with the
//! KEM, KDF, and AEAD of MLS suite `0x0051` (ML-KEM-768, HKDF-SHA384,
//! AES-256-GCM), from the same OpenMLS crypto provider the groups use.

use openmls_rust_crypto::RustCrypto;
use openmls_traits::crypto::OpenMlsCrypto;
use openmls_traits::types::HpkeCiphertext;
use prost::Message;
use zeroize::Zeroizing;

use crate::Error;
use crate::identity::CIPHERSUITE;
use crate::wire::{decode_bounded, fixed, proto};

pub(crate) const KEM_PUBLIC_KEY_BYTES: usize = 1184;
const CIPHERTEXT_VERSION: u32 = 2;

/// The private half of a mailbox's ML-KEM-768 key, kept as the 32-byte seed
/// it is derived from. Only ever stored inside the sealed client checkpoint.
pub(crate) struct KemInbox {
    seed: Zeroizing<[u8; 32]>,
    public_key: Vec<u8>,
}

impl KemInbox {
    pub(crate) fn generate() -> Result<Self, Error> {
        let mut seed = Zeroizing::new([0; 32]);
        getrandom::getrandom(seed.as_mut()).map_err(|_| Error::Entropy)?;
        Self::from_seed(seed)
    }

    pub(crate) fn from_seed(seed: Zeroizing<[u8; 32]>) -> Result<Self, Error> {
        let pair = RustCrypto::default()
            .derive_hpke_keypair(CIPHERSUITE.hpke_config(), seed.as_ref())
            .map_err(|_| Error::InvalidKey)?;
        Ok(Self {
            seed,
            public_key: pair.public,
        })
    }

    pub(crate) fn decode_seed(bytes: &[u8]) -> Result<Self, Error> {
        Self::from_seed(Zeroizing::new(fixed(bytes, Error::MalformedBundle)?))
    }

    pub(crate) fn seed(&self) -> &[u8; 32] {
        &self.seed
    }

    pub(crate) fn public_key(&self) -> &[u8] {
        &self.public_key
    }

    /// Opens a [`seal`]ed ciphertext under the same `info` and `aad`.
    pub(crate) fn open(
        &self,
        info: &[u8],
        aad: &[u8],
        ciphertext: &[u8],
        maximum: usize,
    ) -> Result<Vec<u8>, Error> {
        let wire: proto::GroupInviteCiphertext = decode_bounded(
            ciphertext,
            maximum,
            Error::ResourceLimit("group invite ciphertext bytes"),
            Error::MalformedBundle,
        )?;
        if wire.version != CIPHERTEXT_VERSION || wire.encode_to_vec() != ciphertext {
            return Err(Error::MalformedBundle);
        }
        let crypto = RustCrypto::default();
        let private = crypto
            .derive_hpke_keypair(CIPHERSUITE.hpke_config(), self.seed.as_ref())
            .map_err(|_| Error::InvalidKey)?
            .private;
        crypto
            .hpke_open(
                CIPHERSUITE.hpke_config(),
                &HpkeCiphertext {
                    kem_output: wire.kem_output.into(),
                    ciphertext: wire.ciphertext.into(),
                },
                &private,
                info,
                aad,
            )
            .map_err(|_| Error::Decryption)
    }
}

/// Encrypts `plaintext` to an ML-KEM-768 `public_key`. Each call encapsulates
/// a fresh shared secret; the sender keeps no state.
pub(crate) fn seal(
    public_key: &[u8],
    info: &[u8],
    aad: &[u8],
    plaintext: &[u8],
    maximum: usize,
) -> Result<Vec<u8>, Error> {
    if public_key.len() != KEM_PUBLIC_KEY_BYTES {
        return Err(Error::InvalidKey);
    }
    let sealed = RustCrypto::default()
        .hpke_seal(CIPHERSUITE.hpke_config(), public_key, info, aad, plaintext)
        .map_err(|_| Error::InvalidKey)?;
    let bytes = proto::GroupInviteCiphertext {
        version: CIPHERTEXT_VERSION,
        kem_output: sealed.kem_output.into(),
        ciphertext: sealed.ciphertext.into(),
    }
    .encode_to_vec();
    if bytes.len() > maximum {
        return Err(Error::ResourceLimit("group invite ciphertext bytes"));
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sealed_payload_opens_only_under_its_info_and_aad() {
        let inbox = KemInbox::generate().unwrap();
        assert_eq!(inbox.public_key().len(), KEM_PUBLIC_KEY_BYTES);
        let sealed = seal(inbox.public_key(), b"info", b"aad", b"hello", 4096).unwrap();
        assert_eq!(
            inbox.open(b"info", b"aad", &sealed, 4096).unwrap(),
            b"hello"
        );
        assert!(matches!(
            inbox.open(b"other", b"aad", &sealed, 4096),
            Err(Error::Decryption)
        ));
        assert!(matches!(
            inbox.open(b"info", b"other", &sealed, 4096),
            Err(Error::Decryption)
        ));
        let restored = KemInbox::decode_seed(inbox.seed()).unwrap();
        assert_eq!(restored.public_key(), inbox.public_key());
        assert_eq!(
            restored.open(b"info", b"aad", &sealed, 4096).unwrap(),
            b"hello"
        );
    }
}

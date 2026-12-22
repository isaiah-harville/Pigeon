// SPDX-License-Identifier: MPL-2.0
//! Sealed sender for 1:1 chats (ADR 0016).
//!
//! An MLS `PrivateMessage` names its group id in the clear, and a chat's group
//! id is the same in both directions, so a relay that sees two mailboxes
//! receive the same group id knows they talk. Sealing wraps the message in
//! AES-256-GCM under a key both members export from the chat, so a relay sees
//! only the recipient's mailbox. The receiver tries each chat's key.

use aes_gcm::aead::Aead;
use aes_gcm::aead::Payload;
use aes_gcm::{Aes256Gcm, KeyInit, Nonce};
use openmls_traits::OpenMlsProvider;
use zeroize::Zeroizing;

use super::load;
use crate::Error;
use crate::group::GroupId as PigeonGroupId;
use crate::storage::TransactionalOpenMlsStorage;

/// The MLS exporter label for the seal key, and the associated data prefix.
const SEAL_DOMAIN: &str = "pigeon.pairwise-seal.v1";
pub(crate) const SEAL_KEY_BYTES: usize = 32;
const NONCE_BYTES: usize = 12;

/// The chat's seal key: its MLS exporter secret for [`SEAL_DOMAIN`]. A 1:1
/// chat never commits, so both members derive the same key for its lifetime.
pub(crate) fn seal_key(
    storage: &TransactionalOpenMlsStorage,
    group_id: PigeonGroupId,
) -> Result<Zeroizing<Vec<u8>>, Error> {
    let group = load(storage, group_id)?;
    group
        .export_secret(
            storage.provider().crypto(),
            SEAL_DOMAIN,
            &[],
            SEAL_KEY_BYTES,
        )
        .map(Zeroizing::new)
        .map_err(|_| Error::Mls("export pairwise seal key"))
}

fn associated_data(recipient_mailbox: &[u8]) -> Vec<u8> {
    let mut data = Vec::with_capacity(SEAL_DOMAIN.len() + recipient_mailbox.len());
    data.extend_from_slice(SEAL_DOMAIN.as_bytes());
    data.extend_from_slice(recipient_mailbox);
    data
}

fn cipher(key: &[u8]) -> Result<Aes256Gcm, Error> {
    if key.len() != SEAL_KEY_BYTES {
        return Err(Error::InvalidKey);
    }
    Aes256Gcm::new_from_slice(key).map_err(|_| Error::InvalidKey)
}

/// Seals a chat message for the contact whose mailbox is `recipient_mailbox`.
pub(crate) fn seal(key: &[u8], recipient_mailbox: &[u8], message: &[u8]) -> Result<Vec<u8>, Error> {
    let mut nonce = [0_u8; NONCE_BYTES];
    getrandom::getrandom(&mut nonce).map_err(|_| Error::Entropy)?;
    let ciphertext = cipher(key)?
        .encrypt(
            Nonce::from_slice(&nonce),
            Payload {
                msg: message,
                aad: &associated_data(recipient_mailbox),
            },
        )
        .map_err(|_| Error::ResourceLimit("sealed pairwise message bytes"))?;
    let mut sealed = Vec::with_capacity(NONCE_BYTES + ciphertext.len());
    sealed.extend_from_slice(&nonce);
    sealed.extend_from_slice(&ciphertext);
    Ok(sealed)
}

/// Opens a sealed message addressed to `own_mailbox`, or `None` when `key` is
/// not the key it was sealed under.
pub(crate) fn open(key: &[u8], own_mailbox: &[u8], sealed: &[u8]) -> Option<Vec<u8>> {
    let (nonce, ciphertext) = sealed.split_at_checked(NONCE_BYTES)?;
    cipher(key)
        .ok()?
        .decrypt(
            Nonce::from_slice(nonce),
            Payload {
                msg: ciphertext,
                aad: &associated_data(own_mailbox),
            },
        )
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: [u8; SEAL_KEY_BYTES] = [7; SEAL_KEY_BYTES];
    const BOB: [u8; 32] = [2; 32];

    #[test]
    fn a_sealed_message_opens_only_for_its_recipient_under_its_key() {
        let sealed = seal(&KEY, &BOB, b"mls private message").unwrap();

        assert_eq!(open(&KEY, &BOB, &sealed).unwrap(), b"mls private message");
        assert!(open(&KEY, &[1; 32], &sealed).is_none());
        assert!(open(&[8; SEAL_KEY_BYTES], &BOB, &sealed).is_none());
    }

    #[test]
    fn a_changed_sealed_message_does_not_open() {
        let mut sealed = seal(&KEY, &BOB, b"mls private message").unwrap();
        let last = sealed.len() - 1;
        sealed[last] ^= 1;

        assert!(open(&KEY, &BOB, &sealed).is_none());
        assert!(open(&KEY, &BOB, &sealed[..5]).is_none());
    }

    #[test]
    fn sealing_the_same_message_twice_gives_unrelated_bytes() {
        let first = seal(&KEY, &BOB, b"hello").unwrap();
        let second = seal(&KEY, &BOB, b"hello").unwrap();

        assert_ne!(first, second);
        assert_ne!(first[..NONCE_BYTES], second[..NONCE_BYTES]);
    }
}

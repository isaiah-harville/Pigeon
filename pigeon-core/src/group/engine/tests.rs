// SPDX-License-Identifier: MPL-2.0

use openmls::prelude::tls_codec::Serialize;

use super::mutation::load_group;
use super::{GroupCreationConfig, GroupEngine};
use crate::group::message::encode_content;
use crate::group::{
    CoordinatorBinding, GroupApplication, GroupCiphertext, GroupId, GroupMessageId,
};
use crate::identity::{
    GroupJoinMaterial, IdentityError, IdentityPurpose, PlatformMlsSigner, SecureIdentity,
    Signature, SigningKeypair, SigningPublicKey,
};
use crate::{Error, TransactionalOpenMlsStorage};

const GROUP: GroupId = GroupId::from_bytes([7; 32]);

struct Keys(u8);

impl Keys {
    fn key(&self, purpose: IdentityPurpose) -> SigningKeypair {
        let offset = match purpose {
            IdentityPurpose::Root | IdentityPurpose::Relay => 0,
            IdentityPurpose::Mls => 64,
            IdentityPurpose::GroupCapability(_) => 96,
            IdentityPurpose::GroupRecovery(_) => 128,
        };
        SigningKeypair::from_seed(&[self.0 + offset; 32])
    }
}

impl SecureIdentity for Keys {
    fn ensure_public_key(
        &self,
        purpose: IdentityPurpose,
    ) -> Result<SigningPublicKey, IdentityError> {
        Ok(self.key(purpose).public_key())
    }

    fn sign(&self, purpose: IdentityPurpose, message: &[u8]) -> Result<Signature, IdentityError> {
        Ok(self.key(purpose).sign(message))
    }
}

struct Member {
    keys: Keys,
    storage: TransactionalOpenMlsStorage,
    group: GroupEngine,
}

fn pair() -> (Member, Member) {
    let (alice, bob) = (Keys(1), Keys(2));
    let alice_root = alice.ensure_public_key(IdentityPurpose::Root).unwrap();
    let coordinator =
        CoordinatorBinding::new([8; 32], Keys(3).key(IdentityPurpose::Root).public_key());
    let mut alice_storage = TransactionalOpenMlsStorage::new();
    let mut bob_storage = TransactionalOpenMlsStorage::new();
    let material =
        GroupJoinMaterial::issue(&bob, alice_root, GROUP, [8; 32], &mut bob_storage).unwrap();
    let (alice_group, welcome) = GroupEngine::create(
        &alice,
        &mut alice_storage,
        GroupCreationConfig {
            group_id: GROUP,
            name: "Birds".into(),
            relay_url: "https://relay.example".into(),
            coordinator,
            mesh_enabled: false,
        },
        vec![material],
    )
    .unwrap();
    let bob_group = GroupEngine::join_welcome(&bob, &mut bob_storage, &welcome).unwrap();
    (
        Member {
            keys: alice,
            storage: alice_storage,
            group: alice_group,
        },
        Member {
            keys: bob,
            storage: bob_storage,
            group: bob_group,
        },
    )
}

/// What a modified client could send: `text` with every `?` byte replaced by
/// one that is never valid UTF-8, past this client's own encode check.
fn send_unchecked(sender: &Member, text: &str) -> GroupCiphertext {
    let message_id = GroupMessageId::from_bytes([9; 16]);
    let root = sender
        .keys
        .ensure_public_key(IdentityPurpose::Root)
        .unwrap();
    let mut plaintext = encode_content(
        GROUP,
        sender.group.epoch(),
        root,
        message_id,
        GroupApplication::text(text.into(), None, Vec::new(), 1),
    )
    .unwrap();
    let start = plaintext
        .windows(text.len())
        .position(|window| window == text.as_bytes())
        .unwrap();
    for byte in &mut plaintext[start..start + text.len()] {
        if *byte == b'?' {
            *byte = 0xff;
        }
    }
    let provider = sender.storage.provider();
    let ciphertext = load_group(provider, GROUP)
        .unwrap()
        .create_message(provider, &PlatformMlsSigner::new(&sender.keys), &plaintext)
        .unwrap()
        .tls_serialize_detached()
        .unwrap();
    GroupCiphertext::new(GROUP, sender.group.epoch(), message_id, ciphertext)
}

#[test]
fn text_that_is_not_utf8_is_refused_and_later_messages_still_open() {
    let (mut alice, mut bob) = pair();
    let malformed = send_unchecked(&alice, "not text ????");
    let valid = alice
        .group
        .encrypt_application(
            &alice.keys,
            &mut alice.storage,
            GroupApplication::text(b"still here".to_vec(), None, Vec::new(), 2),
        )
        .unwrap();
    let before = bob.storage.export_checkpoint().unwrap();

    assert!(matches!(
        bob.group.decrypt_application(&mut bob.storage, &malformed),
        Err(Error::MalformedBundle)
    ));

    // A client keeps the state from before a refused entry.
    let mut kept = TransactionalOpenMlsStorage::from_checkpoint(&before).unwrap();
    for storage in [&mut kept, &mut bob.storage] {
        let opened = bob.group.decrypt_application(storage, &valid).unwrap();
        assert_eq!(
            opened.application().text_body(),
            Some(b"still here".as_slice())
        );
    }
}

#[test]
fn text_and_edits_that_are_not_utf8_are_never_sent() {
    let (mut alice, _) = pair();
    let target = GroupMessageId::from_bytes([5; 16]);
    for application in [
        GroupApplication::text(vec![0xff], None, Vec::new(), 1),
        GroupApplication::edit(target, vec![0xff], 1),
    ] {
        assert!(matches!(
            alice
                .group
                .encrypt_application(&alice.keys, &mut alice.storage, application),
            Err(Error::MalformedBundle)
        ));
    }
}

// SPDX-License-Identifier: MPL-2.0

use openmls::prelude::tls_codec::Serialize;
use openmls_traits::OpenMlsProvider;

use super::mutation::load_group;
use super::roster::policy_extensions;
use super::{GroupCreationConfig, GroupEngine, admit_member};
use crate::group::message::encode_content;
use crate::group::{
    CoordinatorBinding, GroupAction, GroupApplication, GroupCiphertext, GroupId, GroupMessageId,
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

/// A Welcome for Carol to the group as `adder` could leave it, whether or not
/// they may add anyone.
fn unchecked_welcome(adder: &Member, admin: &Keys, material: GroupJoinMaterial) -> Vec<u8> {
    let actor = admin.ensure_public_key(IdentityPurpose::Root).unwrap();
    let action = GroupAction::Add {
        actor,
        member_keys: vec![material.member_keys()],
    };
    let (policy, _) = adder.group.policy().apply(&action).unwrap();
    let package = admit_member(adder.group.policy(), actor, &material).unwrap();
    let signer = PlatformMlsSigner::new(&adder.keys);
    let provider = adder.storage.provider();
    load_group(provider, GROUP)
        .unwrap()
        .commit_builder()
        .propose_group_context_extensions(policy_extensions(&policy).unwrap())
        .unwrap()
        .propose_adds([package])
        .load_psks(provider.storage())
        .unwrap()
        .build(provider.rand(), provider.crypto(), &signer, |_| true)
        .unwrap()
        .stage_commit(provider)
        .unwrap()
        .to_welcome_msg()
        .unwrap()
        .tls_serialize_detached()
        .unwrap()
}

#[test]
fn a_welcome_from_a_member_who_is_no_admin_is_refused_and_an_admins_still_opens() {
    let (alice, bob) = pair();
    let carol = Keys(4);
    let mut storage = TransactionalOpenMlsStorage::new();
    let alice_root = alice.keys.ensure_public_key(IdentityPurpose::Root).unwrap();
    let material =
        GroupJoinMaterial::issue(&carol, alice_root, GROUP, [8; 32], &mut storage).unwrap();
    let before = storage.export_checkpoint().unwrap();
    let members = unchecked_welcome(&bob, &alice.keys, material.clone());
    let admins = unchecked_welcome(&alice, &alice.keys, material);

    assert!(matches!(
        GroupEngine::join_welcome(&carol, &mut storage, &members),
        Err(Error::InvalidSignature)
    ));

    let mut kept = TransactionalOpenMlsStorage::from_checkpoint(&before).unwrap();
    GroupEngine::join_welcome(&carol, &mut kept, &admins).unwrap();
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

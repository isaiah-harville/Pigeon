//! Pigeon creates, joins, and accepts MLS objects on suite 0x0051 only.

mod common;

use common::{TestIdentity, member_keys};
use openmls::prelude::*;
use openmls_basic_credential::SignatureKeyPair;
use openmls_rust_crypto::OpenMlsRustCrypto;
use pigeon_core::{
    Error, GroupEngine, GroupId, ReservedKeyPackage, TransactionalOpenMlsStorage, wire_proto,
};
use prost::Message;
use sha2::{Digest, Sha256};
use tls_codec::Serialize as _;

const CLASSICAL: Ciphersuite = Ciphersuite::MLS_128_DHKEMX25519_AES128GCM_SHA256_Ed25519;

fn classical_member(
    name: &[u8],
    provider: &OpenMlsRustCrypto,
) -> (CredentialWithKey, SignatureKeyPair) {
    let signer = SignatureKeyPair::new(CLASSICAL.signature_algorithm()).unwrap();
    signer.store(provider.storage()).unwrap();
    (
        CredentialWithKey {
            credential: BasicCredential::new(name.to_vec()).into(),
            signature_key: signer.public().into(),
        },
        signer,
    )
}

#[test]
fn a_0x0001_key_package_is_refused_by_name() {
    let alice = TestIdentity::new(1);
    let bob = TestIdentity::new(2);
    let keys = member_keys(&alice, bob.root_public(), GroupId::from_bytes([1; 32]));
    let issued = ReservedKeyPackage::issue(
        &alice,
        bob.root_public(),
        &keys,
        &mut TransactionalOpenMlsStorage::new(),
    )
    .unwrap();

    let provider = OpenMlsRustCrypto::default();
    let (credential, signer) = classical_member(b"alice", &provider);
    let classical = KeyPackage::builder()
        .build(CLASSICAL, &provider, &signer, credential)
        .unwrap()
        .key_package()
        .tls_serialize_detached()
        .unwrap();
    let package_hash: [u8; 32] = Sha256::digest(&classical).into();
    let mut reservation = b"pigeon.mls.key-package.consumer.v1".to_vec();
    reservation.extend_from_slice(bob.root_public().as_bytes());
    reservation.extend_from_slice(&package_hash);
    let mut encoded = wire_proto::ReservedKeyPackage::decode(issued.encode().as_slice()).unwrap();
    encoded.key_package = classical;
    encoded.package_hash = package_hash.to_vec();
    encoded.reservation_signature = alice.root.sign(&reservation).to_vec();
    let reserved = ReservedKeyPackage::decode(&encoded.encode_to_vec()).unwrap();

    assert!(matches!(
        reserved.verify_for(bob.root_public()),
        Err(Error::UnsupportedCiphersuite(0x0001))
    ));
}

#[test]
fn a_0x0001_welcome_is_refused_by_name() {
    let alice_provider = OpenMlsRustCrypto::default();
    let bob_provider = OpenMlsRustCrypto::default();
    let (alice_credential, alice_signer) = classical_member(b"alice", &alice_provider);
    let (bob_credential, bob_signer) = classical_member(b"bob", &bob_provider);
    let bob_package = KeyPackage::builder()
        .build(CLASSICAL, &bob_provider, &bob_signer, bob_credential)
        .unwrap();
    let mut group = MlsGroup::new(
        &alice_provider,
        &alice_signer,
        &MlsGroupCreateConfig::builder()
            .ciphersuite(CLASSICAL)
            .use_ratchet_tree_extension(true)
            .build(),
        alice_credential,
    )
    .unwrap();
    let (_, welcome, _) = group
        .add_members(
            &alice_provider,
            &alice_signer,
            core::slice::from_ref(bob_package.key_package()),
        )
        .unwrap();
    let welcome = welcome.tls_serialize_detached().unwrap();

    assert!(matches!(
        GroupEngine::join_welcome(
            &TestIdentity::new(2),
            &mut TransactionalOpenMlsStorage::new(),
            &welcome,
        ),
        Err(Error::UnsupportedCiphersuite(0x0001))
    ));
}

#[test]
fn a_key_package_cannot_carry_another_members_group_keys() {
    let alice = TestIdentity::new(1);
    let carol = TestIdentity::new(3);
    let carols_keys = member_keys(&carol, alice.root_public(), GroupId::from_bytes([1; 32]));

    assert!(matches!(
        ReservedKeyPackage::issue(
            &alice,
            alice.root_public(),
            &carols_keys,
            &mut TransactionalOpenMlsStorage::new(),
        ),
        Err(Error::InvalidSignature)
    ));
}

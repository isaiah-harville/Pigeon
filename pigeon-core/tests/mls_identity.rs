mod common;

use common::{TestIdentity, member_keys};
use pigeon_core::{
    GroupId, KeyPackagePool, MlsIdentityBinding, ReservedKeyPackage, TransactionalOpenMlsStorage,
};

#[test]
fn mls_key_is_distinct_and_bound_to_the_root_identity() {
    let alice = TestIdentity::new(1);
    let binding = MlsIdentityBinding::create(&alice).unwrap();

    assert_ne!(
        binding.root_public_key().as_slice(),
        binding.mls_public_key().as_slice()
    );
    binding.verify().unwrap();
}

#[test]
fn key_package_is_single_use_and_reserved_to_its_consumer() {
    let alice = TestIdentity::new(1);
    let bob = TestIdentity::new(2);
    let carol = TestIdentity::new(3);
    let mut storage = TransactionalOpenMlsStorage::new();
    let keys = member_keys(&alice, bob.root_public(), GroupId::from_bytes([1; 32]));
    let package =
        ReservedKeyPackage::issue(&alice, bob.root_public(), &keys, &mut storage).unwrap();

    package.verify_for(bob.root_public()).unwrap();
    assert!(package.verify_for(carol.root_public()).is_err());
    let package = ReservedKeyPackage::decode(&package.encode()).unwrap();
    package.verify_for(bob.root_public()).unwrap();
    let mut tampered = package.encode();
    *tampered.last_mut().unwrap() ^= 1;
    assert!(
        ReservedKeyPackage::decode(&tampered)
            .and_then(|package| package.verify_for(bob.root_public()))
            .is_err()
    );

    let mut pool = KeyPackagePool::default();
    pool.insert_for(bob.root_public(), package).unwrap();
    let consumed = pool
        .consume(alice.root_public(), bob.root_public())
        .unwrap();
    assert!(!consumed.tls_bytes().is_empty());
    assert!(
        pool.consume(alice.root_public(), bob.root_public())
            .is_err()
    );
}

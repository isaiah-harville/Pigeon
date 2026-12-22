mod common;

use common::{TestIdentity, member_keys, public_key};
use pigeon_core::{GroupId, ReservedKeyPackage, TransactionalOpenMlsStorage};

#[test]
fn openmls_state_round_trips_as_an_opaque_checkpoint() {
    let identity = TestIdentity::new(8);
    let mut transaction = TransactionalOpenMlsStorage::new();
    let keys = member_keys(&identity, public_key(7), GroupId::from_bytes([7; 32]));
    ReservedKeyPackage::issue(&identity, public_key(7), &keys, &mut transaction).unwrap();
    let before = transaction.entry_count();
    assert!(before > 0);

    let checkpoint = transaction.export_checkpoint().unwrap();
    let restored = TransactionalOpenMlsStorage::from_checkpoint(&checkpoint).unwrap();
    assert_eq!(restored.entry_count(), before);
    assert_eq!(restored.export_checkpoint().unwrap(), checkpoint);
}

#[test]
fn discarded_transaction_does_not_mutate_its_base_checkpoint() {
    let identity = TestIdentity::new(9);
    let base = TransactionalOpenMlsStorage::new();
    let base_checkpoint = base.export_checkpoint().unwrap();

    let mut candidate = TransactionalOpenMlsStorage::from_checkpoint(&base_checkpoint).unwrap();
    let keys = member_keys(&identity, public_key(6), GroupId::from_bytes([6; 32]));
    ReservedKeyPackage::issue(&identity, public_key(6), &keys, &mut candidate).unwrap();
    assert!(candidate.entry_count() > base.entry_count());
    drop(candidate);

    assert_eq!(base.export_checkpoint().unwrap(), base_checkpoint);
}

use tempfile::tempdir;

use super::store::{receipt_transcript, Config, CoordinatorReceipt, Store, StoreError};
use crate::durable::{CoordinatorJournal, DurableError, COORDINATOR_DATABASE};
use crate::signing::{Signature, SigningKey, SIGNATURE_BYTES};

pub(crate) fn open_store(directory: &tempfile::TempDir, config: Config, now: u64) -> Store {
    let signer = SigningKey::from_seed(&[77; 32]);
    let journal = CoordinatorJournal::open(directory.path(), &signer.public_key()).unwrap();
    Store::durable(config, signer, journal, now).unwrap()
}

fn store(config: Config) -> (tempfile::TempDir, Store) {
    let directory = tempdir().unwrap();
    let store = open_store(&directory, config, 0);
    (directory, store)
}

#[test]
fn coordinator_receipts_form_one_signed_append_only_chain() {
    let (_directory, mut store) = store(store_config());
    let first = store
        .submit([1; 32], [9; 32], 7, b"first".to_vec(), 1)
        .unwrap();
    let second = store
        .submit([1; 32], [9; 32], 7, b"second".to_vec(), 2)
        .unwrap();

    assert_eq!(first.sequence, 1);
    assert_eq!(second.sequence, 2);
    assert_eq!(second.prior_receipt_hash, first.receipt_hash());
    assert!(first.verify(&store.public_key()));
    assert!(second.verify(&store.public_key()));
    assert_eq!(store.fetch([1; 32], 0).len(), 2);
}

#[test]
fn coordinator_duplicate_candidate_keeps_one_sequence() {
    let (_directory, mut store) = store(store_config());
    let first = store
        .submit([2; 32], [9; 32], 4, b"same".to_vec(), 1)
        .unwrap();
    let replay = store
        .submit([2; 32], [9; 32], 4, b"same".to_vec(), 2)
        .unwrap();

    assert_eq!(first, replay);
    assert_eq!(store.fetch([2; 32], 0).len(), 1);
}

#[test]
fn coordinator_bounds_candidates_per_epoch_and_bytes() {
    let (_directory, mut store) = store(store_config());
    store.submit([3; 32], [1; 32], 9, vec![0; 4], 1).unwrap();
    store.submit([3; 32], [1; 32], 9, vec![1; 4], 1).unwrap();
    assert_eq!(
        store.submit([3; 32], [1; 32], 9, vec![2; 4], 1),
        Err(StoreError::CapabilityEpochCapacity)
    );
    store.submit([3; 32], [2; 32], 9, vec![3; 4], 1).unwrap();
    assert_eq!(
        store.submit([3; 32], [2; 32], 9, vec![9; 4], 1),
        Err(StoreError::EpochCapacity)
    );
    assert_eq!(
        store.submit([4; 32], [1; 32], 1, vec![0; 1025], 1),
        Err(StoreError::OversizedCandidate)
    );
}

#[test]
fn coordinator_expiry_reclaims_opaque_candidates_without_reusing_sequences() {
    let (_directory, mut store) = store(store_config());
    let first = store
        .submit([5; 32], [9; 32], 1, b"old".to_vec(), 1)
        .unwrap();
    store.expire_at(62);
    assert!(store.fetch([5; 32], 0).is_empty());
    let next = store
        .submit([5; 32], [9; 32], 2, b"new".to_vec(), 62)
        .unwrap();
    assert_eq!(next.sequence, first.sequence + 1);
}

#[test]
fn expired_head_only_logs_do_not_consume_active_log_capacity() {
    let mut limits = store_config();
    limits.max_logs = 1;
    let (_directory, mut store) = store(limits);
    let first = store
        .submit([5; 32], [9; 32], 1, b"old".to_vec(), 1)
        .unwrap();
    store.expire_at(62);
    store
        .submit([6; 32], [9; 32], 1, b"other".to_vec(), 62)
        .unwrap();
    assert_eq!(
        store.submit([5; 32], [9; 32], 2, b"blocked".to_vec(), 62),
        Err(StoreError::AtCapacity)
    );
    store.expire_at(123);
    let resumed = store
        .submit([5; 32], [9; 32], 2, b"resumed".to_vec(), 123)
        .unwrap();
    assert_eq!(resumed.sequence, first.sequence + 1);
    assert_eq!(resumed.prior_receipt_hash, first.receipt_hash());
}

#[test]
fn durable_head_only_logs_do_not_block_restart_at_capacity() {
    let directory = tempdir().unwrap();
    let mut limits = store_config();
    limits.max_logs = 1;
    let mut store = open_store(&directory, limits.clone(), 1);
    let first = store
        .submit([5; 32], [9; 32], 1, b"old".to_vec(), 1)
        .unwrap();
    drop(store);

    let mut restored = open_store(&directory, limits, 62);
    restored
        .submit([6; 32], [9; 32], 1, b"other".to_vec(), 62)
        .unwrap();
    restored.expire_at(123);
    let resumed = restored
        .submit([5; 32], [9; 32], 2, b"resumed".to_vec(), 123)
        .unwrap();
    assert_eq!(resumed.sequence, first.sequence + 1);
    assert_eq!(resumed.prior_receipt_hash, first.receipt_hash());
}

#[test]
fn durable_coordinator_chain_survives_restart_and_rejects_a_new_signer() {
    let directory = tempdir().unwrap();
    let mut original = open_store(&directory, store_config(), 1);
    let first = original
        .submit([8; 32], [9; 32], 1, b"first".to_vec(), 1)
        .unwrap();
    drop(original);

    let mut restored = open_store(&directory, store_config(), 2);
    let second = restored
        .submit([8; 32], [9; 32], 2, b"second".to_vec(), 2)
        .unwrap();
    assert_eq!(second.sequence, first.sequence + 1);
    assert_eq!(second.prior_receipt_hash, first.receipt_hash());
    drop(restored);

    assert!(matches!(
        CoordinatorJournal::open(
            directory.path(),
            &SigningKey::from_seed(&[78; 32]).public_key(),
        ),
        Err(DurableError::CoordinatorKeyMismatch)
    ));
}

fn reopen_after(directory: &tempfile::TempDir, tamper: &str) -> Result<Store, DurableError> {
    let connection =
        rusqlite::Connection::open(directory.path().join(COORDINATOR_DATABASE)).unwrap();
    connection.execute(tamper, []).unwrap();
    drop(connection);
    let signer = SigningKey::from_seed(&[77; 32]);
    let journal = CoordinatorJournal::open(directory.path(), &signer.public_key()).unwrap();
    Store::durable(store_config(), signer, journal, 2)
}

#[test]
fn durable_coordinator_rejects_a_tampered_receipt_on_restart() {
    for (tamper, error) in [
        (
            "UPDATE candidates SET signature = zeroblob(3309)",
            "invalid coordinator receipt chain",
        ),
        (
            "UPDATE candidates SET signature = substr(signature, 1, 3308)",
            "receipt signature",
        ),
        (
            "UPDATE candidates SET signature = zeroblob(64)",
            "receipt signature",
        ),
    ] {
        let directory = tempdir().unwrap();
        let mut store = open_store(&directory, store_config(), 1);
        store
            .submit([8; 32], [9; 32], 1, b"first".to_vec(), 1)
            .unwrap();
        drop(store);
        assert!(
            matches!(reopen_after(&directory, tamper), Err(DurableError::Corrupt(what)) if what == error),
            "{tamper}"
        );
    }
}

fn core_receipt(receipt: &CoordinatorReceipt) -> pigeon_core::CoordinatorReceipt {
    pigeon_core::CoordinatorReceipt {
        coordination_id: receipt.coordination_id,
        sequence: receipt.sequence,
        prior_receipt_hash: receipt.prior_receipt_hash,
        claimed_base_epoch: receipt.claimed_base_epoch,
        entry_hash: receipt.entry_hash,
        signature: pigeon_core::Signature::from_bytes(receipt.signature.as_bytes()).unwrap(),
    }
}

#[test]
fn pigeon_core_accepts_relay_receipts_under_the_relay_key_only() {
    let (_directory, mut store) = store(store_config());
    let first = store
        .submit([1; 32], [9; 32], 7, b"first".to_vec(), 1)
        .unwrap();
    let second = store
        .submit([1; 32], [9; 32], 7, b"second".to_vec(), 2)
        .unwrap();
    let relay_key =
        pigeon_core::SigningPublicKey::from_bytes(store.public_key().as_bytes()).unwrap();
    let other_key = pigeon_core::SigningPublicKey::from_bytes(
        SigningKey::from_seed(&[78; 32]).public_key().as_bytes(),
    )
    .unwrap();

    let mut chain = pigeon_core::CoordinatorChain::new([1; 32], relay_key);
    assert_eq!(chain.accept(&core_receipt(&first), b"first"), Ok(true));
    assert_eq!(chain.accept(&core_receipt(&second), b"second"), Ok(true));
    assert_eq!(core_receipt(&second).receipt_hash(), second.receipt_hash());
    assert!(!core_receipt(&first).verify(&other_key, b"first"));
    assert!(!core_receipt(&first).verify(&relay_key, b"forged"));
}

#[test]
fn receipt_under_another_domain_or_key_is_refused() {
    let signer = SigningKey::from_seed(&[77; 32]);
    let transcript = receipt_transcript([1; 32], 1, [0; 32], 7, [2; 32]);
    let receipt = CoordinatorReceipt {
        coordination_id: [1; 32],
        sequence: 1,
        prior_receipt_hash: [0; 32],
        claimed_base_epoch: 7,
        entry_hash: [2; 32],
        signature: signer.sign(&transcript),
    };
    assert!(receipt.verify(&signer.public_key()));
    assert!(!receipt.verify(&SigningKey::from_seed(&[78; 32]).public_key()));

    let mut other_domain = transcript.clone();
    other_domain.splice(..4, *b"evil");
    let forged = CoordinatorReceipt {
        signature: signer.sign(&other_domain),
        ..receipt.clone()
    };
    assert!(!forged.verify(&signer.public_key()));
    assert_eq!(Signature::from_bytes(&[0; SIGNATURE_BYTES - 1]), None);
}

#[test]
fn a_restart_with_lower_limits_keeps_every_signed_candidate() {
    let directory = tempdir().unwrap();
    let mut store = open_store(&directory, store_config(), 1);
    for (log, candidate) in [
        ([1; 32], b"first"),
        ([1; 32], b"other"),
        ([2; 32], b"third"),
    ] {
        store
            .submit(log, [9; 32], 0, candidate.to_vec(), 1)
            .unwrap();
    }
    drop(store);
    let lower = Config {
        max_logs: 1,
        max_candidates_per_log: 1,
        max_candidates_per_epoch: 1,
        max_candidates_per_capability_per_epoch: 1,
        max_candidate_bytes: 1,
        max_log_bytes: 1,
        max_total_bytes: 1,
        ..store_config()
    };
    let mut restored = open_store(&directory, lower, 2);
    assert_eq!(restored.fetch([1; 32], 0).len(), 2);
    assert_eq!(restored.fetch([2; 32], 0).len(), 1);
    assert!(restored.submit([1; 32], [9; 32], 1, vec![1], 2).is_err());
}

#[test]
fn one_log_cannot_hold_more_than_its_byte_limit() {
    let directory = tempfile::tempdir().unwrap();
    let mut limits = store_config();
    limits.max_log_bytes = 10;
    let mut store = open_store(&directory, limits, 0);
    store.submit([1; 32], [1; 32], 0, vec![1; 6], 1).unwrap();
    assert_eq!(
        store.submit([1; 32], [2; 32], 0, vec![2; 6], 1),
        Err(StoreError::AtCapacity)
    );
    assert!(store.submit([2; 32], [2; 32], 0, vec![2; 6], 1).is_ok());
}

fn store_config() -> Config {
    Config {
        max_logs: 4,
        max_candidates_per_log: 8,
        max_candidates_per_epoch: 3,
        max_candidates_per_capability_per_epoch: 2,
        max_candidate_bytes: 1024,
        max_log_bytes: 1024,
        max_total_bytes: 4096,
        max_fetch_batch_bytes: 2048,
        ttl_secs: 60,
    }
}

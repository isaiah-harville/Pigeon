use std::time::Duration;

use super::{Config, Service, Store, StoreError};
use crate::mailbox::protocol::ServerMsg;
use crate::socket::outbound::tests::{TestSocket, socket};
use crate::source::tests::source;

/// `(id, ciphertext)` of everything stored for `mailbox`, oldest first.
fn stored(store: &Store, mailbox: [u8; 32]) -> Vec<(String, String)> {
    let mut sent = std::collections::HashSet::new();
    std::iter::from_fn(|| store.next_unsent(mailbox, &mut sent))
        .map(|frame| match frame {
            ServerMsg::Envelope { id, ciphertext, .. } => (id, ciphertext),
            other => panic!("expected an envelope, got {other:?}"),
        })
        .collect()
}

fn read_inbox(service: &Service, mailbox: [u8; 32], connection_id: u64) -> TestSocket {
    let (outbox, client) = socket();
    let service = service.clone();
    let new_mail = service.subscribe(mailbox, connection_id, outbox.clone());
    tokio::spawn(async move { service.deliver(mailbox, outbox, new_mail).await });
    client
}

fn config() -> Config {
    Config {
        ttl_secs: 60,
        max_mailboxes: 2,
        max_entries_per_mailbox: 2,
        max_entry_bytes: 32,
        max_total_bytes: 64,
        max_deposits_per_minute: 2,
    }
}

#[test]
fn acknowledged_deposit_survives_restart_until_owner_ack() {
    let directory = tempfile::tempdir().unwrap();
    let address = [7; 32];
    let mut store = Store::open(directory.path(), config(), 1).unwrap();
    let id = store.deposit(address, "opaque".into(), 1).unwrap();
    drop(store);
    let mut restored = Store::open(directory.path(), config(), 2).unwrap();
    assert_eq!(stored(&restored, address)[0].0, id);
    assert_eq!(stored(&restored, address)[0].1, "opaque");
    restored.ack(address, &id);
    drop(restored);
    let reopened = Store::open(directory.path(), config(), 3).unwrap();
    assert!(stored(&reopened, address).is_empty());
}

#[test]
fn quota_and_rate_rejections_do_not_evict_acknowledged_ciphertext() {
    let directory = tempfile::tempdir().unwrap();
    let mut store = Store::open(directory.path(), config(), 1).unwrap();
    let address = [7; 32];
    let first = store.deposit(address, "first".into(), 1).unwrap();
    store.deposit(address, "second".into(), 1).unwrap();
    assert_eq!(
        store.deposit(address, "third".into(), 1),
        Err(StoreError::AtCapacity)
    );
    assert_eq!(stored(&store, address).len(), 2);
    assert!(stored(&store, address).iter().any(|(id, _)| *id == first));
    store.expire(62).unwrap();
    assert!(stored(&store, address).is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_reader_gets_stored_then_live_deposits_once_each() {
    let directory = tempfile::tempdir().unwrap();
    let service = Service::open(directory.path(), config(), 1).unwrap();
    let address = [7; 32];
    let first = service
        .deposit(&source(), address, "stored".into(), 1)
        .unwrap();
    let mut reader = read_inbox(&service, address, 42);
    assert_eq!(reader.next().await.unwrap()["id"], first.as_str());
    let second = service
        .deposit(&source(), address, "live".into(), 1)
        .unwrap();
    assert_eq!(reader.next().await.unwrap()["id"], second.as_str());
    let more = tokio::time::timeout(Duration::from_secs(1), reader.next());
    assert!(more.await.is_err());
    assert_eq!(stored(&service.0.lock().unwrap(), address).len(), 2);
}

#[test]
fn total_byte_quota_counts_utf8_bytes() {
    let directory = tempfile::tempdir().unwrap();
    let mut limits = config();
    limits.max_total_bytes = 8;
    limits.max_entries_per_mailbox = 3;
    limits.max_deposits_per_minute = 10;
    let mut store = Store::open(directory.path(), limits, 1).unwrap();
    store.deposit([7; 32], "🕊".into(), 1).unwrap();
    store.deposit([7; 32], "🕊".into(), 1).unwrap();
    assert_eq!(
        store.deposit([7; 32], "🕊".into(), 1),
        Err(StoreError::AtCapacity)
    );
}

#[tokio::test(start_paused = true)]
async fn a_third_inbox_reader_replaces_the_oldest() {
    let directory = tempfile::tempdir().unwrap();
    let service = Service::open(directory.path(), config(), 1).unwrap();
    let address = [7; 32];
    let mut readers: Vec<_> = (1..=3)
        .map(|connection_id| read_inbox(&service, address, connection_id))
        .collect();
    service
        .deposit(&source(), address, "opaque".into(), 1)
        .unwrap();
    assert_eq!(readers[0].next().await, None);
    assert_eq!(readers[1].next().await.unwrap()["ciphertext"], "opaque");
    assert_eq!(readers[2].next().await.unwrap()["ciphertext"], "opaque");
}

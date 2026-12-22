// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! The hub against a relay on a loopback socket: a message the client cannot
//! take yet is asked for again, and an outage leaves one copy of each item.

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::net::TcpListener;
use tokio::sync::mpsc;

use super::test_relay::{eventually, TestRelay};
use super::{Hub, Update};
use crate::client::tests::{drain, paired};
use crate::client::Client;
use crate::event::EventBody;
use crate::tls::{self, TlsRoots};

fn hub(client: &Arc<Mutex<Client>>) -> (Hub, mpsc::UnboundedReceiver<Update>) {
    let (updates, receiver) = mpsc::unbounded_channel();
    let tls = tls::client_config(&TlsRoots::WebPki).unwrap();
    (Hub::new(client.clone(), updates, tls), receiver)
}

/// A directory where the core checkpoint's next generation is written makes
/// every core command fail to persist, also for root.
fn writable(dir: &Path, yes: bool) {
    let next = dir.join("checkpoint.tmp");
    if yes {
        std::fs::remove_dir(next).unwrap();
    } else {
        std::fs::create_dir(next).unwrap();
    }
}

/// Queues `text` for Bob and puts it on the relay as `id`.
fn deposit(alice: &mut Client, relay: &TestRelay, id: &str, text: &str) {
    let bob = alice.resolve("bob").unwrap();
    alice.send_text(&bob, text).unwrap();
    let deposits = alice.pending_deposits().unwrap();
    relay.store(id, &deposits[0].frame);
    alice.deposit_confirmed(&deposits[0].item_id);
    drain(alice);
}

fn texts(client: &Arc<Mutex<Client>>) -> Vec<String> {
    drain(&mut client.lock().unwrap())
        .into_iter()
        .filter_map(|body| match body {
            EventBody::Message { text, .. } => Some(text),
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn a_message_the_vault_could_not_take_is_asked_for_again() {
    for dropped in [false, true] {
        let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let (mut alice, mut bob) = paired(a_dir.path(), b_dir.path());
        let relay = TestRelay::start().await;
        bob.set_relays(vec![relay.url.clone()]).unwrap();
        if dropped {
            // No contact owes a receipt for the move, so only the waiting
            // message keeps the relay being read.
            bob.set_relays(Vec::new()).unwrap();
            for deposit in bob.pending_deposits().unwrap() {
                bob.deposit_confirmed(&deposit.item_id);
            }
            bob.forget_moves();
            drain(&mut bob);
            assert!(bob.is_draining(&relay.url));
        }
        deposit(&mut alice, &relay, "early", "while the disk was full");
        let bob = Arc::new(Mutex::new(bob));
        let (hub, _updates) = hub(&bob);

        writable(b_dir.path(), false);
        hub.start(true);
        eventually("the first subscription", || relay.subscriptions() > 0).await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(relay.waiting(), ["early"], "never acked unapplied");
        writable(b_dir.path(), true);

        eventually("the second delivery", || relay.waiting().is_empty()).await;
        assert_eq!(texts(&bob), ["while the disk was full"]);
    }
}

const OUTAGE: Duration = Duration::from_millis(1_500);

#[tokio::test]
async fn an_outage_leaves_one_copy_of_each_item_to_publish() {
    let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (mut alice, _bob) = paired(a_dir.path(), b_dir.path());
    let reserved = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = reserved.local_addr().unwrap();
    drop(reserved);
    let mut to_bob = alice.resolve("bob").unwrap();
    to_bob.relays = vec![format!("ws://{address}/ws")];
    alice.set_contact_relays(&to_bob);
    for text in ["one", "two", "three"] {
        alice.send_text(&to_bob, text).unwrap();
    }
    let alice = Arc::new(Mutex::new(alice));
    let (hub, _updates) = hub(&alice);
    hub.start(false);
    for _ in 0..50 {
        hub.kick();
        tokio::time::sleep(OUTAGE / 50).await;
    }

    let relay = TestRelay::listen(TcpListener::bind(address).await.unwrap());
    eventually("every item is stored", || hub.pending_count() == 0).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(relay.published().len(), 3, "{:?}", relay.published());
}

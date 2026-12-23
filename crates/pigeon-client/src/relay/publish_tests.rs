// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! How long the hub stays connected to a contact's relay, which sees the
//! user's IP address for as long as it does.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::time::Instant;

use super::apart::Apart;
use super::publish::Held;
use super::test_relay::{eventually, TestRelay};
use super::{Hub, Updates, OUTBOX_SWEEP};
use crate::client::tests::devices::{person, Devices};
use crate::client::tests::paired;
use crate::client::Client;
use crate::tls::{self, TlsRoots};

const LINGER: Duration = Duration::from_secs(120);
/// Longer than any reconnect backoff.
const WHILE: Duration = Duration::from_secs(60);

/// Alice's hub, which receives nothing, and Bob on relays of the test's own.
struct Sender {
    hub: Hub,
    client: Arc<Mutex<Client>>,
    _dirs: [tempfile::TempDir; 2],
}

impl Sender {
    fn new(bobs: &[&TestRelay]) -> Self {
        let dirs = [tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap()];
        let (mut alice, _bob) = paired(dirs[0].path(), dirs[1].path());
        let mut to_bob = alice.resolve("bob").unwrap();
        to_bob.relays = bobs.iter().map(|relay| relay.url.clone()).collect();
        alice.set_contact_relays(&to_bob);
        let client = Arc::new(Mutex::new(alice));
        let tls = tls::client_config(&TlsRoots::WebPki).unwrap();
        Self {
            hub: Hub::new(client.clone(), Updates::default(), tls),
            client,
            _dirs: dirs,
        }
    }

    fn online(bobs: &[&TestRelay]) -> Self {
        let sender = Self::new(bobs);
        sender.hub.start(false);
        sender
    }

    fn prefer(&self, relay: &TestRelay) {
        let mut client = self.client.lock().unwrap();
        let bob = client.resolve("bob").unwrap();
        client.set_preferred_relay(&bob, Some(&relay.url)).unwrap();
    }

    fn queue(&self, text: &str) {
        let mut client = self.client.lock().unwrap();
        let bob = client.resolve("bob").unwrap();
        client.send_text(&bob, text).unwrap();
    }

    fn send(&self, text: &str) {
        self.queue(text);
        self.hub.kick();
    }

    fn typing(&self) {
        let mut client = self.client.lock().unwrap();
        let bob = client.resolve("bob").unwrap();
        client.set_typing(&bob, true).unwrap();
        drop(client);
        self.hub.kick();
    }

    /// Types until a signal reaches `relay`: the first one only opens the
    /// connection.
    async fn type_over_an_open_connection(&self, relay: &TestRelay) {
        self.typing();
        eventually("the connection opens", || {
            self.hub
                .publishing
                .lock()
                .unwrap()
                .keys()
                .any(|lane| lane.url == relay.url)
        })
        .await;
        let before = relay.published().len();
        self.typing();
        eventually("the relay passes typing on", || {
            relay.published().len() > before
        })
        .await;
    }
}

#[tokio::test]
async fn the_connection_closes_once_the_relay_stored_the_last_item() {
    let relay = TestRelay::start().await;
    let alice = Sender::online(&[&relay]);
    for round in 1..=2 {
        alice.send("hello");
        eventually("the relay stores it", || relay.published().len() == round).await;
        let stored = std::time::Instant::now();
        eventually("the connection closes", || relay.open() == 0).await;
        assert!(stored.elapsed() < OUTBOX_SWEEP / 2, "it waited for a timer");
        assert_eq!(relay.connections(), round);
        assert_eq!(alice.hub.pending_count(), 0);
    }
}

#[tokio::test]
async fn the_connection_stays_open_until_the_relay_confirms() {
    let relay = TestRelay::start().await;
    relay.hold_receipts();
    let alice = Sender::online(&[&relay]);
    alice.send("hello");
    eventually("the relay has it", || relay.published().len() == 1).await;
    tokio::time::pause();
    tokio::time::sleep(Duration::from_secs(15)).await;
    assert_eq!((relay.connections(), relay.open()), (1, 1));
    assert_eq!(alice.hub.pending_count(), 1);
}

#[tokio::test]
async fn typing_holds_the_connection_for_two_minutes_after_the_last_signal() {
    let relay = TestRelay::start().await;
    let alice = Sender::online(&[&relay]);
    alice.type_over_an_open_connection(&relay).await;

    tokio::time::pause();
    tokio::time::sleep(LINGER - Duration::from_secs(20)).await;
    let last = Instant::now();
    alice.typing();
    eventually("the relay passes it on", || relay.published().len() == 2).await;
    alice.send("a message in between");
    eventually("the relay stores it", || relay.published().len() == 3).await;
    tokio::time::sleep_until(last + LINGER - Duration::from_secs(1)).await;
    assert_eq!((relay.connections(), relay.open()), (1, 1));

    tokio::time::sleep(Duration::from_secs(3)).await;
    assert_eq!((relay.connections(), relay.open()), (1, 0));
}

#[tokio::test]
async fn a_dropped_connection_with_nothing_to_send_is_not_opened_again() {
    let relay = TestRelay::start().await;
    let alice = Sender::online(&[&relay]);
    alice.type_over_an_open_connection(&relay).await;

    relay.hang_up();
    eventually("the relay hangs up", || relay.open() == 0).await;
    tokio::time::pause();
    tokio::time::sleep(WHILE).await;
    assert_eq!(relay.connections(), 1);
    assert!(alice.hub.failing.lock().unwrap().is_empty());

    alice.send("hello again");
    eventually("the relay stores it", || relay.published().len() == 2).await;
}

#[tokio::test]
async fn a_message_sent_before_the_publisher_sees_it_is_idle_uses_the_same_connection() {
    let relay = TestRelay::start().await;
    let alice = Sender::new(&[&relay]);
    let waiting = &mut Held::default();
    alice.queue("one");
    alice.hub.dispatch_pending(waiting);
    eventually("the relay stores it", || alice.hub.pending_count() == 0).await;

    // The publisher's task cannot run between these.
    alice.hub.dispatch_pending(waiting);
    alice.queue("two");
    alice.hub.dispatch_pending(waiting);

    eventually("the relay stores both", || relay.published().len() == 2).await;
    assert_eq!(relay.connections(), 1);
}

#[tokio::test]
async fn a_message_sent_while_the_connection_closes_opens_another() {
    let relay = TestRelay::start().await;
    let alice = Sender::new(&[&relay]);
    let waiting = &mut Held::default();
    alice.queue("one");
    alice.hub.dispatch_pending(waiting);
    eventually("the relay stores it", || alice.hub.pending_count() == 0).await;

    alice.hub.dispatch_pending(waiting);
    let started = std::time::Instant::now();
    while !alice.hub.publishers.lock().unwrap().is_empty() {
        assert!(started.elapsed() < Duration::from_secs(20), "never closed");
        tokio::task::yield_now().await;
    }
    assert_eq!(relay.open(), 1, "the relay has not seen it close yet");
    alice.queue("two");
    alice.hub.dispatch_pending(waiting);

    // No outbox runs here, so no sweep could rescue it.
    eventually("the relay stores both", || relay.published().len() == 2).await;
    assert_eq!(relay.connections(), 2);
}

#[tokio::test]
async fn a_preferred_relay_that_went_idle_still_goes_first_and_alone() {
    let (preferred, other) = (TestRelay::start().await, TestRelay::start().await);
    let alice = Sender::online(&[&other, &preferred]);
    alice.prefer(&preferred);
    for round in 1..=2 {
        alice.send("hello");
        eventually("it stores the message", || {
            preferred.published().len() == round
        })
        .await;
        eventually("the connection closes", || preferred.open() == 0).await;
    }
    alice.type_over_an_open_connection(&preferred).await;
    assert_eq!(other.connections(), 0);
}

#[tokio::test]
async fn copies_for_the_users_own_devices_use_a_connection_of_their_own() {
    let relay = TestRelay::start().await;
    let mut devices = Devices::unsigned(&["alice", "alice", "bob"]);
    let (phone, bob) = (0, 2);
    for device in 0..3 {
        devices
            .at(device)
            .set_relays(vec![relay.url.clone()])
            .unwrap();
    }
    devices.sign_in();
    devices.at(phone).add_person(&person("bob")).unwrap();
    devices.at(bob).add_person(&person("alice")).unwrap();
    devices.settle();
    devices
        .at(phone)
        .send_text(&person("bob"), "hello")
        .unwrap();
    let client = Arc::new(Mutex::new(devices.take(phone)));
    let tls = tls::client_config(&TlsRoots::WebPki).unwrap();
    let hub = Hub::new(client, Updates::default(), tls);

    hub.dispatch_pending(&mut Held::default());
    eventually("Bob's copy is stored", || relay.published().len() == 1).await;
    assert_eq!(relay.connections(), 1);
    let mut held = Held::default();
    held.apart = Apart::after(|| Duration::ZERO);
    hub.dispatch_pending(&mut held);
    eventually("the laptop's copy is stored", || {
        relay.published().len() == 2
    })
    .await;
    assert_eq!(relay.connections(), 2);
}

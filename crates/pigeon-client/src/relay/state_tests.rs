// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! What a hub tells its host about its relays, and what it tells them about
//! push tokens, against a relay on a loopback socket.

use std::sync::{Arc, Mutex};

use super::test_relay::{eventually, TestRelay};
use super::*;
use crate::tls::{self, TlsRoots};
use crate::vault::{Vault, TEST_COST};

fn client(dir: &std::path::Path, relays: Vec<String>) -> Arc<Mutex<Client>> {
    let vault = Vault::create(dir, "pw", TEST_COST).unwrap();
    let client = Client::create(Arc::new(vault), "Bob", relays).unwrap();
    Arc::new(Mutex::new(client))
}

fn hub(client: &Arc<Mutex<Client>>) -> Hub {
    let tls = tls::client_config(&TlsRoots::WebPki).unwrap();
    Hub::new(client.clone(), Updates::default(), tls)
}

#[tokio::test]
async fn each_relay_has_a_state_of_its_own_until_the_hub_stops() {
    let up = TestRelay::start().await;
    let old = TestRelay::start_incompatible(9, 11).await;
    let down = "ws://127.0.0.1:1/ws".to_owned();
    let dir = tempfile::tempdir().unwrap();
    let relays = vec![up.url.clone(), old.url.clone(), down.clone()];
    let hub = hub(&client(dir.path(), relays));
    hub.start(true);

    eventually("every relay was tried", || {
        let states = hub.relay_states();
        states.len() == 3
            && states[&up.url] == RelayState::Online
            && states[&old.url]
                == RelayState::Incompatible {
                    min_protocol: 9,
                    max_protocol: 11,
                }
            && matches!(states[&down], RelayState::Offline { .. })
    })
    .await;
    assert_eq!(hub.online_relays(), [up.url]);
    hub.stop().await;
    assert!(hub.relay_states().is_empty());
}

#[tokio::test]
async fn a_probe_tells_a_relay_from_none_and_names_nobody() {
    let up = TestRelay::start().await;
    let old = TestRelay::start_incompatible(1, 2).await;
    let tls = tls::client_config(&TlsRoots::WebPki).unwrap();
    assert_eq!(probe(&up.url, &tls).await.unwrap().protocol, 6);
    assert_eq!(up.subscriptions(), 0);
    assert_eq!(
        probe(&old.url, &tls).await,
        Err(LinkError::Incompatible {
            min_protocol: 1,
            max_protocol: 2
        })
    );
    assert!(matches!(
        probe("ws://127.0.0.1:1/ws", &tls).await,
        Err(LinkError::Failed(_))
    ));
}

#[tokio::test]
async fn a_relay_forgets_a_token_taken_back_while_nothing_was_connected() {
    let relay = TestRelay::start().await;
    let dir = tempfile::tempdir().unwrap();
    let client = client(dir.path(), vec![relay.url.clone()]);
    let set = |token: Option<&str>| {
        let token = token.map(|hex| PushToken::parse(hex).unwrap());
        client.lock().unwrap().set_push_token(token).unwrap();
    };
    set(Some("a1"));
    let first = hub(&client);
    first.start(true);
    eventually("the relay has the token", || relay.push_tokens() == ["a1"]).await;
    first.stop().await;

    set(Some("b2"));
    set(None);
    let second = hub(&client);
    second.start(true);
    eventually("the relay forgot both tokens", || {
        relay.push_tokens().is_empty() && client.lock().unwrap().relays_to_unregister().is_empty()
    })
    .await;
}

/// Registers a token on `relay`, then drops the relay and starts to drain it.
async fn drop_with_token(relay: &TestRelay, client: &Arc<Mutex<Client>>) -> Hub {
    let token = PushToken::parse("a1").unwrap();
    client.lock().unwrap().set_push_token(Some(token)).unwrap();
    let first = hub(client);
    first.start(true);
    eventually("the relay has the token", || relay.push_tokens() == ["a1"]).await;
    first.stop().await;
    client.lock().unwrap().set_relays(Vec::new()).unwrap();
    let second = hub(client);
    second.start(true);
    eventually("the relay is being drained", || relay.subscriptions() == 2).await;
    second
}

#[tokio::test]
async fn a_dropped_relay_wakes_the_device_until_it_is_drained_and_then_forgets_the_token() {
    let relay = TestRelay::start().await;
    let dir = tempfile::tempdir().unwrap();
    let client = client(dir.path(), vec![relay.url.clone()]);
    let _hub = drop_with_token(&relay, &client).await;
    assert_eq!(relay.push_tokens(), ["a1"]);
    eventually("the relay is left", || {
        !client.lock().unwrap().is_reading(&relay.url)
    })
    .await;
    assert_eq!(relay.push_tokens(), [""; 0]);
    assert!(client.lock().unwrap().relays_to_unregister().is_empty());
}

#[tokio::test]
async fn a_relay_that_never_forgets_the_token_is_still_left() {
    let relay = TestRelay::start().await;
    relay.ignore_unregister();
    let dir = tempfile::tempdir().unwrap();
    let client = client(dir.path(), vec![relay.url.clone()]);
    let _hub = drop_with_token(&relay, &client).await;
    eventually("the relay is left", || {
        !client.lock().unwrap().is_reading(&relay.url)
    })
    .await;
    assert!(client.lock().unwrap().relays_to_unregister().is_empty());
}

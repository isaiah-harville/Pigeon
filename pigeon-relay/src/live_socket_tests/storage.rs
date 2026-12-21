// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! What a relay that is out of room does with mail, over the wire.

use serde_json::{json, Value};

use super::mailbox::address_of;
use super::{config, start, Socket};
use crate::app;
use crate::signing::SigningKey;

impl Socket {
    fn deposit(&mut self, mailbox: &str, ciphertext: &str) -> Value {
        self.send(json!({"type":"publish","recipient":mailbox,"ciphertext":ciphertext,"request_id":"item-1"}));
        self.receive()
    }
}

fn owner() -> (SigningKey, String) {
    let key = SigningKey::from_seed(&[41; 32]);
    let mailbox = address_of(&key);
    (key, mailbox)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_full_mailbox_refuses_new_mail_and_accepts_the_retry_after_an_ack() {
    let directory = tempfile::tempdir().unwrap();
    let mut settings = config(&directory);
    settings.mailbox.max_queue = 2;
    let (address, server) = start(app::build_state(settings).unwrap()).await;
    let (key, mailbox) = owner();
    let mut sender = Socket::connect_mailbox(address);
    assert_eq!(sender.deposit(&mailbox, "first")["type"], "published");
    assert_eq!(sender.deposit(&mailbox, "second")["type"], "published");
    let refused = sender.deposit(&mailbox, "third");
    assert_eq!(refused["message"], "relay at capacity");
    assert_eq!(refused["request_id"], "item-1");

    let mut reader = Socket::connect_mailbox(address);
    assert_eq!(reader.claim("subscribe", &mailbox, &key)["type"], "ok");
    for expected in ["first", "second"] {
        let envelope = reader.receive();
        assert_eq!(envelope["ciphertext"], expected);
        reader.send(json!({"type":"ack","id":envelope["id"]}));
    }
    reader.ping();
    assert_eq!(sender.deposit(&mailbox, "third")["type"], "published");
    assert_eq!(reader.receive()["ciphertext"], "third");
    server.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_restart_with_lower_limits_still_delivers_accepted_mail() {
    let directory = tempfile::tempdir().unwrap();
    let mut settings = config(&directory);
    let (key, mailbox) = owner();
    let state = app::build_state(settings.clone()).unwrap();
    let (address, server) = start(state).await;
    let mut sender = Socket::connect_mailbox(address);
    for ciphertext in ["first", "second", "third"] {
        assert_eq!(sender.deposit(&mailbox, ciphertext)["type"], "published");
    }
    server.abort();

    settings.mailbox.max_queue = 1;
    let (address, server) = start(app::build_state(settings).unwrap()).await;
    let mut reader = Socket::connect_mailbox(address);
    assert_eq!(reader.claim("subscribe", &mailbox, &key)["type"], "ok");
    for expected in ["first", "second", "third"] {
        assert_eq!(reader.receive()["ciphertext"], expected);
    }
    server.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn an_uppercase_address_reaches_its_owner_and_ids_are_not_a_count() {
    let directory = tempfile::tempdir().unwrap();
    let (address, server) = start(app::build_state(config(&directory)).unwrap()).await;
    let (key, mailbox) = owner();
    let mut sender = Socket::connect_mailbox(address);
    let first = sender.deposit(&mailbox.to_uppercase(), "first");
    let second = sender.deposit(&mailbox, "second");
    let number = |reply: &Value| u128::from_str_radix(reply["id"].as_str().unwrap(), 16).unwrap();
    assert!(number(&first).abs_diff(number(&second)) > 1000);

    let mut reader = Socket::connect_mailbox(address);
    let claimed = reader.claim("subscribe", &mailbox.to_uppercase(), &key);
    assert_eq!(claimed["type"], "ok");
    assert_eq!(reader.receive()["ciphertext"], "first");
    assert_eq!(reader.receive()["ciphertext"], "second");
    server.abort();
}

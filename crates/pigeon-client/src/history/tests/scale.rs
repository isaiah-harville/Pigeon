// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! How long reading and searching take in a history that grew for years. Run it
//! with
//! `cargo test --release -p pigeon-client --features history -- --ignored --nocapture a_million`.

use std::time::Instant;

use super::super::fact::{HistoryFact, MessageFact};
use super::super::key::EntryKeys;
use super::super::rows::DAY_MS;
use super::*;

const TOTAL: usize = 1_000_000;
const CHATS: usize = 200;
const YEARS: i64 = 10;
const RUNS: usize = 21;

fn chat(number: usize) -> Conversation {
    let mut id = [0; 48];
    id[..8].copy_from_slice(&(number as u64).to_be_bytes());
    Conversation::Direct(PersonId::Device(MemberId::from_bytes(&id).unwrap()))
}

/// The median and the slowest of [`RUNS`] runs, in milliseconds.
fn timed(what: &str, mut run: impl FnMut()) {
    let mut times: Vec<f64> = (0..RUNS)
        .map(|_| {
            let started = Instant::now();
            run();
            started.elapsed().as_secs_f64() * 1_000.0
        })
        .collect();
    times.sort_by(f64::total_cmp);
    println!(
        "{what}: {:.2} ms (slowest {:.2})",
        times[RUNS / 2],
        times[RUNS - 1]
    );
}

#[test]
#[ignore = "takes minutes; a measurement, not a check"]
fn a_million_messages_over_ten_years() {
    let mut phone = Device::first();
    let key = HistoryKey::generate(None, START).unwrap();
    let keys = EntryKeys::of(&key);
    let span = YEARS * 365 * DAY_MS;
    let started = Instant::now();
    for first in (0..TOTAL).step_by(5_000) {
        let entries: Vec<_> = (first..(first + 5_000).min(TOTAL))
            .map(|n| {
                // Half of all messages are in one chat.
                let conversation = chat(if n % 2 == 0 { 0 } else { n % CHATS });
                let word = if n == 10 { "needle" } else { "hay" };
                let fact = HistoryFact::Message(MessageFact {
                    reference: MessageRef::direct(member(ALICE), &format!("{n:036}")),
                    mine: false,
                    group_person: None,
                    conversation,
                    recorded_at_ms: START + span / TOTAL as i64 * n as i64,
                    sent_at_ms: 0,
                    content: text_content(&format!("message {n} with some {word} in it")),
                });
                keys.seal(fact.id(), &fact.encode()).unwrap()
            })
            .collect();
        phone
            .history
            .import(&entries, std::slice::from_ref(&key), HistoryOrigin::Store)
            .unwrap();
    }
    let secs = started.elapsed().as_secs_f64();
    println!("import: {TOTAL} entries in {secs:.1} s, sealing included");
    let bytes = std::fs::metadata(&phone.path).unwrap().len();
    println!("database: {} MB", bytes / 1_000_000);

    timed("open the database", || {
        History::open_at(&phone.path, &[1; 32]).unwrap();
    });
    timed("latest 50 of the largest chat", || {
        let page = phone.history.messages(&chat(0), None, 50).unwrap();
        assert_eq!(page.len(), 50);
    });
    timed("latest 50 of a small chat", || {
        let page = phone.history.messages(&chat(7), None, 50).unwrap();
        assert_eq!(page.len(), 50);
    });
    timed("the chat list", || {
        assert_eq!(phone.history.conversations().unwrap().len(), CHATS / 2 + 1);
    });
    timed("search, 50 recent matches", || {
        let page = phone.history.search("hay", None, None, 50).unwrap();
        assert_eq!(page.messages.len(), 50);
    });
    timed("search, one call that finds nothing", || {
        let page = phone.history.search("needle", None, None, 50).unwrap();
        assert!(page.messages.is_empty() && page.next.is_some());
    });
    let started = Instant::now();
    let (mut before, mut calls) = (None, 0);
    loop {
        let page = phone.history.search("needle", None, before, 50).unwrap();
        calls += 1;
        before = page.next;
        if !page.messages.is_empty() {
            break;
        }
    }
    let secs = started.elapsed().as_secs_f64();
    println!("search, the oldest message: {secs:.1} s in {calls} calls");
    let synchronous = "PRAGMA synchronous = FULL";
    phone.history.db.execute_batch(synchronous).unwrap();
    let mut now = phone.now;
    let mut n = 0;
    let alice = phone.author(member(ALICE));
    timed("record one message", || {
        n += 1;
        now += 1_000;
        let observed = Observed::Message {
            conversation: chat(0),
            by: alice,
            id: format!("new {n}"),
            sent_at_ms: 0,
            content: text_content("a new message"),
        };
        phone.history.record(vec![observed], None, now).unwrap();
    });
    let started = Instant::now();
    phone.history.clear(&chat(0)).unwrap();
    let secs = started.elapsed().as_secs_f64();
    println!("clear the largest chat: {secs:.1} s");
}

// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! The sync after an approval: whatever stops, it goes on, and it ends for a
//! device that is not the user's any more.

use super::approval::{all, asked, overhear, Home, PHONE, TABLET};
use super::approval_code::tell;
use super::history::recorded;
use super::*;
use crate::client::approval::{Fetched, Job};
use crate::history::tests::{MemoryKeys, MemoryStore};
use crate::history::{Conversation, HistoryKey, HistoryKeys, HistoryOption};

const RELAY: &str = "wss://relay.example/ws";

fn long(n: usize) -> String {
    format!("{n} {}", "x".repeat(60 * 1024))
}

/// An approved tablet, and a phone with more to send than one window holds.
fn approved_with_much_to_send() -> Home {
    let mut home = asked();
    // Nobody types this much, so it goes into the history the way a sync
    // between the user's own devices would put it there.
    let bob = Conversation::Direct(super::devices::person("bob"));
    let sender = home.id(super::approval::BOB);
    let phone = home.devices.at(PHONE);
    let texts: Vec<_> = (0..90).map(long).collect();
    crate::history::tests::fill(phone.history_mut().unwrap(), bob, sender, &texts);
    home.approve(PHONE, TABLET);
    home
}

fn count(home: &mut Home) -> usize {
    home.chat(TABLET).len()
}

#[test]
fn a_sync_goes_on_after_either_device_restarts_at_any_step() {
    let mut home = approved_with_much_to_send();
    let mut sizes = Vec::new();
    for round in 0..60 {
        let moved = home.carry(PHONE);
        home.reopen(PHONE);
        home.devices.settle_among(&[PHONE, TABLET]);
        home.reopen(TABLET);
        let taken = home.carry(TABLET);
        home.reopen(TABLET);
        home.devices.settle_among(&[TABLET, PHONE]);
        home.reopen(PHONE);
        sizes.push(count(&mut home));
        if moved + taken == 0 {
            assert!(round > 2, "it took several windows");
            break;
        }
    }
    assert!(sizes.windows(2).all(|pair| pair[0] <= pair[1]));
    assert!(sizes[0] > 0 && sizes[0] < 92, "a part at a time: {sizes:?}");
    assert_eq!(home.chat(TABLET), home.chat(PHONE));
    let transfers = home.devices.at(TABLET).history_transfers().unwrap();
    assert!(transfers[0].is_finished);
    assert_eq!(transfers[0].messages, 92);
    let sent = home.devices.at(PHONE).history_transfers().unwrap();
    assert_eq!(sent[0].messages, 92, "each counted once");
}

#[test]
fn a_crash_between_taking_a_bundle_and_saying_so_applies_nothing_twice() {
    let mut home = asked();
    home.approve(PHONE, TABLET);
    home.carry(PHONE);
    home.devices.settle();
    let before = home.devices.at(TABLET).directory.encode().unwrap();
    home.carry(TABLET);
    assert_eq!(home.chat(TABLET), all());
    // The history was written and the directory was not.
    let tablet = home.devices.at(TABLET);
    tablet.directory = crate::directory::Directory::decode(&before).unwrap();
    tablet.save().unwrap();
    home.reopen(TABLET);
    home.sync();
    assert_eq!(home.chat(TABLET), all());
    assert!(home.devices.at(PHONE).history_transfers().unwrap()[0].is_finished);
}

#[test]
fn dropping_a_device_stops_a_sync_in_progress() {
    for is_rejected in [false, true] {
        let mut home = approved_with_much_to_send();
        home.carry(PHONE);
        let blobs = home.blobs();
        home.devices.settle();
        home.carry(TABLET);
        home.devices.settle();
        let id = home.id(TABLET);
        if is_rejected {
            home.devices.at(PHONE).reject_device(&id).unwrap();
        } else {
            home.unlist(TABLET, &[PHONE]);
        }
        let had = count(&mut home);
        home.sync();
        assert_eq!(home.blobs(), blobs, "nothing more was stored");
        assert!(had < 92);
        assert!(home
            .devices
            .at(PHONE)
            .history_transfers()
            .unwrap()
            .is_empty());
    }
}

#[test]
fn not_now_takes_back_bundles_that_no_relay_told_of_yet() {
    let mut home = approved_with_much_to_send();
    home.carry(PHONE);
    let blobs = home.blobs();
    assert!(blobs > 0);
    let id = home.id(TABLET);
    home.devices.at(PHONE).decline_history(&id).unwrap();
    home.sync();
    assert_eq!(home.blobs(), blobs, "nothing more was stored");
    assert!(home.chat(TABLET).is_empty());
}

#[test]
fn a_device_approved_after_not_now_gets_everything() {
    for rounds in 1..4 {
        let mut home = approved_with_much_to_send();
        for _ in 0..rounds {
            home.carry(PHONE);
            home.devices.settle();
            home.carry(TABLET);
        }
        let id = home.id(TABLET);
        // What the tablet says it took is still on its way.
        home.devices.at(PHONE).decline_history(&id).unwrap();
        home.approve(PHONE, TABLET);
        home.sync();
        assert_eq!(home.chat(TABLET), home.chat(PHONE));
        let taken = home.devices.at(TABLET).history_transfers().unwrap();
        assert_eq!((taken[0].messages, taken[0].is_finished), (92, true));
    }
}

#[test]
fn a_bundle_that_its_relay_lost_is_made_again() {
    let mut home = asked();
    home.approve(PHONE, TABLET);
    home.carry(PHONE);
    home.relays.relay(RELAY, |relay| relay.blobs.clear());
    home.sync();
    assert_eq!(home.chat(TABLET), all());
}

#[test]
fn a_bundle_that_its_relay_keeps_losing_is_made_again_the_next_day() {
    let mut home = asked();
    home.approve(PHONE, TABLET);
    for _ in 0..8 {
        home.carry(PHONE);
        home.relays.relay(RELAY, |relay| relay.blobs.clear());
        home.devices.settle();
        home.carry(TABLET);
        home.devices.settle();
    }
    home.sync();
    assert!(home.chat(TABLET).is_empty(), "the phone gave up for today");
    home.devices.at(PHONE).a_day_passes_for_bundles();
    home.sync();
    assert_eq!(home.chat(TABLET), all());
}

#[test]
fn a_bundle_that_cannot_be_read_is_not_counted_and_comes_again() {
    let mut home = asked();
    home.approve(PHONE, TABLET);
    home.carry(PHONE);
    home.devices.settle();
    let phone = home.id(PHONE);
    let tablet = home.devices.at(TABLET);
    let Some(Job::Fetch(fetch)) = tablet.next_job(&phone).unwrap() else {
        panic!("a bundle to fetch");
    };
    let from_a_newer_version = Fetched::Bytes(b"another format".to_vec().into());
    tablet.fetched(&fetch, from_a_newer_version).unwrap();
    home.sync();
    assert!(home.chat(TABLET).is_empty());
    assert!(!home.devices.at(PHONE).history_transfers().unwrap()[0].is_finished);
    home.devices.at(PHONE).a_day_passes_for_bundles();
    home.sync();
    assert_eq!(home.chat(TABLET), all());
}

#[test]
fn what_was_taken_of_an_earlier_approval_counts_for_nothing_now() {
    let mut home = asked();
    home.approve(PHONE, TABLET);
    home.carry(PHONE);
    let earlier = proto::HistoryProgress {
        transfer_id: vec![9; 16],
        sequence: 1,
    };
    let note = proto::history_note::Body::Taken(earlier);
    tell(&mut home, TABLET, PHONE, note);
    overhear(&mut home, TABLET, PHONE);
    assert!(!home.devices.at(PHONE).history_transfers().unwrap()[0].is_finished);
}

#[test]
fn a_sync_waits_for_a_relay_that_is_down() {
    let mut home = asked();
    home.approve(PHONE, TABLET);
    home.relays.relay(RELAY, |relay| relay.offline = true);
    let phone = Arc::new(std::sync::Mutex::new(home.devices.take(PHONE)));
    let courier = crate::relay::handover::Courier {
        client: phone.clone(),
        relays: home.relays.clone(),
    };
    let runtime = tokio::runtime::Builder::new_current_thread().build();
    assert!(runtime.unwrap().block_on(courier.carry_all()).is_err());
    drop(courier);
    let phone = Arc::into_inner(phone).unwrap().into_inner().unwrap();
    home.devices.put(PHONE, phone);
    home.relays.relay(RELAY, |relay| relay.offline = false);
    home.sync();
    assert_eq!(home.chat(TABLET), all());
}

#[test]
fn messages_deleted_before_or_during_a_sync_do_not_come_back() {
    let mut home = asked();
    home.approve(PHONE, TABLET);
    let bob = Conversation::Direct(super::devices::person("bob"));
    let delete = |home: &mut Home, device: usize, text: &str| {
        let history = home.devices.at(device).history_mut().unwrap();
        let messages = history.messages(&bob, None, 100).unwrap();
        let wanted = |message: &&crate::history::HistoryMessage| matches!(&message.body, crate::history::HistoryBody::Text { text: held, .. } if held == text);
        let id = messages.iter().find(wanted).unwrap().message.clone();
        history.delete_for_me(&id).unwrap();
    };
    delete(&mut home, PHONE, "from Bob");
    home.carry(PHONE);
    home.devices.settle();
    home.carry(TABLET);
    assert_eq!(home.chat(TABLET), [recorded(true, "from Alice")]);
    delete(&mut home, TABLET, "from Alice");
    home.sync();
    assert!(home.chat(TABLET).is_empty());
}

/// The tablet asked the phone, so a bundle from any other device, or before the
/// phone and the tablet have a code, is not taken.
#[test]
fn a_new_device_takes_nothing_from_a_device_it_did_not_ask() {
    let mut home = asked();
    let laptop = home.open();
    home.list(&[PHONE, TABLET, laptop]);
    home.devices.settle();
    let entries = crate::history::tests::relay_attachment("bundle", b"bundle");
    let bundle = proto::HistoryBundle {
        sequence: 1,
        entries: entries.to_bytes(),
        key: HistoryKey::generate(None, 1)
            .unwrap()
            .to_secret_bytes()
            .to_vec(),
        is_last: true,
        transfer_id: vec![1; 16],
    };
    let tablet = home.id(TABLET);
    let command = ClientCommand::tell_device_of_history(
        "forged",
        new_uuid(),
        tablet,
        proto::history_note::Body::Bundle(bundle),
        vec![],
    );
    home.devices.at(laptop).execute(command.unwrap()).unwrap();
    home.devices.settle();
    assert_eq!(home.carry(TABLET), 0);
}

#[test]
fn no_note_holds_a_key_of_the_persons_own_store() {
    let mut home = asked();
    let keys = MemoryKeys::default();
    let phone = home.devices.at(PHONE);
    phone
        .use_history(HistoryOption::Store {
            keys: Arc::new(keys.clone()),
            store: Arc::new(MemoryStore::default()),
        })
        .unwrap();
    sync_history(phone).unwrap();
    home.approve(PHONE, TABLET);
    home.carry(PHONE);
    let bundles: Vec<_> = overhear(&mut home, PHONE, TABLET)
        .into_iter()
        .filter_map(|note| match note {
            proto::history_note::Body::Bundle(bundle) => Some(bundle.key),
            _ => None,
        })
        .collect();
    assert_eq!(bundles.len(), 1);
    let stored = keys.all().unwrap();
    assert_eq!(stored.len(), 1);
    assert_ne!(*stored[0].to_secret_bytes(), bundles[0]);
}

fn bundles(notes: Vec<proto::history_note::Body>) -> Vec<proto::HistoryBundle> {
    let bundle = |note| match note {
        proto::history_note::Body::Bundle(bundle) => Some(bundle),
        _ => None,
    };
    notes.into_iter().filter_map(bundle).collect()
}

#[test]
fn an_upload_of_an_ended_approval_is_not_counted_in_the_next() {
    let mut home = asked();
    home.approve(PHONE, TABLET);
    let tablet = home.id(TABLET);
    let phone = home.devices.at(PHONE);
    let Some(Job::Upload(upload)) = phone.next_job(&tablet).unwrap() else {
        panic!("a bundle to store");
    };
    phone.decline_history(&tablet).unwrap();
    home.approve(PHONE, TABLET);
    let entries = crate::history::tests::relay_attachment("bundle", &upload.bundle.bytes);
    let phone = home.devices.at(PHONE);
    phone.uploaded(&upload, &entries).unwrap();
    assert!(bundles(overhear(&mut home, PHONE, TABLET)).is_empty());
    home.sync();
    assert_eq!(home.chat(TABLET), all());
}

#[test]
fn a_device_added_again_gets_no_note_of_the_approval_before() {
    let mut home = approved_with_much_to_send();
    home.carry(PHONE);
    home.added.insert(TABLET, 5);
    home.version = 4;
    let list = home.devices.list_of(
        "alice",
        5,
        |device| home.added[&device],
        |device| [PHONE, TABLET].contains(&device),
    );
    home.devices.at(PHONE).apply_device_list(&list).unwrap();
    assert!(bundles(overhear(&mut home, PHONE, TABLET)).is_empty());
}

#[test]
fn a_late_note_of_an_ended_approval_does_not_stop_the_next_one() {
    let mut home = approved_with_much_to_send();
    home.carry(PHONE);
    let late = bundles(overhear(&mut home, PHONE, TABLET)).remove(0);
    // The tablet starts over, which ends the approval.
    let challenge = proto::history_note::Body::Challenge(vec![1; 32]);
    tell(&mut home, PHONE, TABLET, challenge);
    home.devices.settle();
    home.approve(PHONE, TABLET);
    home.carry(PHONE);
    home.devices.settle();
    let note = proto::history_note::Body::Bundle(late);
    tell(&mut home, PHONE, TABLET, note);
    home.sync();
    assert_eq!(home.chat(TABLET), home.chat(PHONE));
}

#[test]
fn not_now_takes_back_the_bundles_behind_a_lost_one() {
    let mut home = approved_with_much_to_send();
    home.carry(PHONE);
    let phone = home.devices.at(PHONE);
    let transfer_id = phone.transfer_to_newer_device();
    let missing = proto::HistoryProgress {
        transfer_id,
        sequence: 1,
    };
    let note = proto::history_note::Body::Missing(missing);
    tell(&mut home, TABLET, PHONE, note);
    overhear(&mut home, TABLET, PHONE);
    let id = home.id(TABLET);
    home.devices.at(PHONE).decline_history(&id).unwrap();
    assert!(bundles(overhear(&mut home, PHONE, TABLET)).is_empty());
}

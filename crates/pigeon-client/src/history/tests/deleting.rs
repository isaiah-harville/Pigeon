// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! A deletion wins, whatever the order, and nobody brings a message back.

use super::*;

#[test]
fn a_device_that_was_offline_cannot_bring_a_deleted_message_back() {
    let mut phone = Device::first();
    let secret = phone.gets(ALICE, member(ALICE), "1", "secret");
    phone.gets_edit(ALICE, member(ALICE), "e", "1", "secret, edited");
    phone.gets(ALICE, member(ALICE), "2", "keep");
    phone.sync();
    let mut tablet = Device::beside(&phone, 2);
    tablet.sync();
    phone.history.delete_for_me(&secret).unwrap();
    phone.sync();

    // The tablet was offline. Its relay hands it the message again.
    tablet.gets(ALICE, member(ALICE), "1", "secret");
    tablet.gets_edit(ALICE, member(ALICE), "e", "1", "secret, edited");
    let mut devices = [phone, tablet];
    settle(&mut devices);
    for device in &devices {
        assert_eq!(device.lines(ALICE), ["keep"]);
        assert!(device.history.message(&secret).unwrap().is_none());
    }
    let count = devices[0].store.entries().len();
    assert_eq!(count, 2, "one message and one marker are left");
}

#[test]
fn a_message_that_arrives_after_its_marker_is_dropped() {
    let mut phone = Device::first();
    let message = phone.gets(ALICE, member(ALICE), "1", "secret");
    phone.sync();
    phone.history.delete_for_me(&message).unwrap();
    phone.sync();
    let mut tablet = Device::beside(&phone, 2);
    tablet.sync();
    tablet.gets(ALICE, member(ALICE), "1", "secret");
    assert!(tablet.lines(ALICE).is_empty());
}

#[test]
fn deleting_for_everyone_leaves_a_notice_in_place_on_every_device() {
    let mut phone = Device::first();
    phone.gets(ALICE, member(ALICE), "1", "before");
    phone.gets(ALICE, member(ALICE), "2", "oops");
    phone.gets(ALICE, member(ALICE), "3", "after");
    phone.sync();
    let mut tablet = Device::beside(&phone, 2);
    tablet.sync();
    phone.gets_deletion(ALICE, member(ALICE), "2");
    tablet.gets_edit(ALICE, member(ALICE), "e", "2", "oops, edited");
    let mut devices = [phone, tablet];
    settle(&mut devices);
    for device in &mut devices {
        assert_eq!(device.lines(ALICE), ["before", "-", "after"]);
        device.gets(ALICE, member(ALICE), "2", "oops");
        assert_eq!(device.lines(ALICE), ["before", "-", "after"]);
    }
    let notice = MessageRef::direct(member(ALICE), "2");
    devices[1].history.delete_for_me(&notice).unwrap();
    settle(&mut devices);
    for device in &devices {
        assert_eq!(device.lines(ALICE), ["before", "after"]);
    }
}

#[test]
fn clearing_a_chat_leaves_a_message_nobody_has_seen_yet() {
    let mut phone = Device::first();
    phone.gets(ALICE, member(ALICE), "1", "one");
    phone.gets(ALICE, member(ALICE), "2", "two");
    phone.gets(BOB, member(BOB), "1", "Bob's");
    phone.sync();
    let mut tablet = Device::beside(&phone, 2);
    tablet.sync();
    phone.history.clear(&chat_with(ALICE)).unwrap();
    assert_eq!(phone.history.conversations().unwrap(), [chat_with(BOB)]);

    // Alice wrote this before the chat was cleared, on a phone with no signal.
    tablet.now -= 10 * MINUTE;
    tablet.gets(ALICE, member(ALICE), "3", "are you coming?");
    let mut devices = [phone, tablet];
    settle(&mut devices);
    for device in &devices {
        assert_eq!(device.lines(ALICE), ["are you coming?"]);
        assert_eq!(device.lines(BOB), ["Bob's"]);
    }
}

#[test]
fn deleting_everything_reaches_a_device_that_was_offline() {
    let mut phone = Device::first();
    phone.gets(ALICE, member(ALICE), "1", "old");
    phone.gets_deletion(ALICE, member(ALICE), "9");
    phone.sync();
    let old_key = phone.keys.all().unwrap()[0].id();
    let old_copy = phone.store.entries();
    let mut tablet = Device::beside(&phone, 2);
    tablet.sync();
    tablet.gets(BOB, member(BOB), "2", "only the tablet has this");

    phone.now += MINUTE;
    phone.history.delete_all(phone.now).unwrap();
    assert!(phone.history.conversations().unwrap().is_empty());
    phone.sync();
    let keys = phone.keys.all().unwrap();
    assert!(keys.iter().all(|key| key.id() != old_key));

    tablet.now += 2 * MINUTE;
    tablet.gets(BOB, member(BOB), "3", "after the deletion");
    // It writes once more under the old key before the change reaches it.
    let _ = tablet.sync();
    let mut devices = [phone, tablet];
    settle(&mut devices);
    for device in &devices {
        assert!(device.lines(ALICE).is_empty());
        assert_eq!(device.lines(BOB), ["after the deletion"]);
    }
    let store = devices[0].store.clone();
    assert!(store.entries().iter().all(|entry| entry.key_id != old_key));

    let mut new_phone = Device::beside(&devices[0], 3);
    store.put(&old_copy).unwrap();
    new_phone.sync();
    assert_eq!(new_phone.lines(BOB), ["after the deletion"]);
    assert!(new_phone.lines(ALICE).is_empty(), "the old key is gone");
}

#[test]
fn deleting_everything_includes_what_a_lost_device_had_put_in_the_store() {
    let mut phone = Device::first();
    phone.gets(ALICE, member(ALICE), "1", "old");
    phone.sync();
    let mut lost = Device::beside(&phone, 2);
    lost.gets(BOB, member(BOB), "2", "the phone never saw this");
    lost.sync();
    let mut tablet = Device::beside(&phone, 3);
    tablet.sync();
    drop(lost);
    phone.now += MINUTE;
    phone.history.delete_all(phone.now).unwrap();
    let mut devices = [phone, tablet];
    settle(&mut devices);
    for device in &devices {
        assert!(device.history.conversations().unwrap().is_empty());
    }
}

/// The clocks of two devices differ, so a message that came after the deletion
/// can carry an earlier time.
#[test]
fn a_new_device_keeps_a_message_that_came_after_everything_was_deleted() {
    let mut phone = Device::first();
    phone.gets(ALICE, member(ALICE), "1", "old");
    phone.now += 10 * MINUTE;
    phone.history.delete_all(phone.now).unwrap();
    phone.sync();
    let mut tablet = Device::beside(&phone, 2);
    tablet.sync();
    tablet.gets(ALICE, member(ALICE), "2", "after");
    tablet.sync();
    let mut entries = phone.store.entries();
    entries.reverse();
    phone.store.replace(entries);
    let mut new_phone = Device::beside(&phone, 3);
    new_phone.sync();
    assert_eq!(new_phone.lines(ALICE), ["after"]);
}

#[test]
fn a_deletion_of_everything_finishes_after_a_failure_at_any_step() {
    for calls in 0..8 {
        let mut phone = Device::first();
        for id in 0..20 {
            phone.gets(ALICE, member(ALICE), &id.to_string(), "old");
        }
        phone.sync();
        phone.history.delete_all(phone.now).unwrap();
        *phone.store.fail_after.lock().unwrap() = Some(calls);
        let failed = phone.try_sync().is_err();
        *phone.store.fail_after.lock().unwrap() = None;
        phone.sync();
        assert_eq!(phone.keys.all().unwrap().len(), 1, "failed: {failed}");
        let mut tablet = Device::beside(&phone, 2);
        tablet.sync();
        assert!(tablet.lines(ALICE).is_empty());
        let left = phone.store.entries().len();
        assert_eq!(left, 2, "what was deleted, and that everything was");
    }
}

#[test]
fn an_ephemeral_chat_leaves_nothing_in_history() {
    let mut phone = Device::first();
    phone.gets(ALICE, member(ALICE), "1", "recorded");
    let toggle = |on| Observed::Ephemeral {
        conversation: chat_with(ALICE),
        on,
    };
    phone.observe(toggle(true));
    phone.gets(ALICE, member(ALICE), "2", "vanishes");
    phone.gets_edit(ALICE, member(ALICE), "e", "2", "vanishes too");
    phone.gets(BOB, member(BOB), "1", "Bob's");
    phone.gets_deletion(ALICE, member(ALICE), "1");
    assert_eq!(phone.lines(ALICE), ["-"], "an older message can still go");
    phone.sync();
    assert_eq!(phone.store.entries().len(), 2);
    phone.observe(toggle(false));
    phone.gets(ALICE, member(ALICE), "3", "recorded again");
    assert_eq!(phone.lines(ALICE), ["-", "recorded again"]);
}

// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! The time limits on a contact's changes count from the first copy of the
//! message that any of the person's devices has.

use super::super::fact::{DeletionFact, HistoryFact};
use super::super::key::EntryKeys;
use super::super::rows::DAY_MS;
use super::told::{alice, delete, edit, texts};
use super::*;

/// The phone has a message of 30 days ago, and the tablet is new.
pub(super) fn phone_and_tablet() -> [Device; 2] {
    let mut phone = Device::first();
    phone.gets_content(alice(), member(ALICE), "1", text_content("old"));
    phone.sync();
    phone.now += 30 * DAY_MS;
    let mut tablet = Device::beside(&phone, 2);
    tablet.now = phone.now;
    [phone, tablet]
}

pub(super) fn send_again(device: &mut Device, text: &str) {
    device.gets_content(alice(), member(ALICE), "1", text_content(text));
}

fn assert_all_show(devices: &[Device], expected: &str) {
    for device in devices {
        assert_eq!(texts(device, &alice()), [expected]);
    }
    let mut new_device = Device::beside(&devices[0], 99);
    while new_device.sync().more {}
    assert_eq!(texts(&new_device, &alice()), [expected], "a new device");
}

#[test]
fn a_late_edit_of_a_message_sent_again_shows_on_no_device() {
    let mut devices = phone_and_tablet();
    send_again(&mut devices[1], "old");
    edit(&mut devices[1], alice());
    settle(&mut devices);
    assert_all_show(&devices, "old");
}

#[test]
fn a_late_deletion_of_a_message_sent_again_deletes_on_no_device() {
    let mut devices = phone_and_tablet();
    send_again(&mut devices[1], "old");
    delete(&mut devices[1], alice(), ALICE, "1");
    settle(&mut devices);
    assert_all_show(&devices, "old");
}

fn put_in_store(device: &Device, fact: &HistoryFact) {
    let key = EntryKeys::of(&device.keys.all().unwrap()[0]);
    let entry = key.seal(fact.id(), &fact.encode()).unwrap();
    device.store.put(&[entry]).unwrap();
}

fn deletion(mine: bool, at_ms: i64) -> HistoryFact {
    let target = MessageRef::direct(member(ALICE), "1");
    HistoryFact::Deletion(DeletionFact {
        from: target.sender,
        target,
        mine,
        recorded_at_ms: at_ms,
        place: None,
    })
}

#[test]
fn a_message_and_its_edit_come_back_after_a_late_deletion_took_them_from_the_store() {
    let mut phone = Device::first();
    phone.gets_content(alice(), member(ALICE), "1", text_content("old"));
    edit(&mut phone, alice());
    phone.sync();
    phone.store.replace(Vec::new());
    put_in_store(&phone, &deletion(false, START + 30 * DAY_MS));
    phone.sync();
    assert_all_show(&[phone], "edited");
}

#[test]
fn an_edit_read_before_the_message_that_undoes_a_deletion_is_read_again() {
    let mut phone = Device::first();
    phone.gets_content(alice(), member(ALICE), "1", text_content("old"));
    let mut tablet = Device::beside(&phone, 2);
    tablet.now += 30 * DAY_MS;
    send_again(&mut tablet, "old");
    delete(&mut tablet, alice(), ALICE, "1");
    tablet.sync();
    phone.keys.arrive();
    edit(&mut phone, alice());
    phone.sync();
    let mut entries = phone.store.entries();
    entries.reverse();
    phone.store.replace(entries);
    while tablet.sync().more {}
    assert_eq!(texts(&tablet, &alice()), ["edited"]);
    assert_all_show(&[phone, tablet], "edited");
}

/// Syncs `device`, and `other` right before `device` removes something.
fn sync_across(mut device: Device, other: Device) -> [Device; 2] {
    let other = Arc::new(Mutex::new(other));
    let syncs = other.clone();
    let before_remove = device.store.before_remove.clone();
    *before_remove.lock().unwrap() = Some(Box::new(move || {
        let mut other = syncs.lock().unwrap();
        other.keys.arrive();
        other.sync();
    }));
    device.sync();
    let Ok(other) = Arc::try_unwrap(other) else {
        panic!("nothing was removed");
    };
    [device, other.into_inner().unwrap()]
}

/// The phone was offline since it got the message. The tablet and a third device
/// got it again.
fn offline_phone_and_two_new() -> [Device; 3] {
    let mut phone = Device::first();
    phone.gets_content(alice(), member(ALICE), "1", text_content("old"));
    let mut tablet = Device::beside(&phone, 2);
    tablet.now += 30 * DAY_MS;
    send_again(&mut tablet, "old");
    tablet.sync();
    let mut third = Device::beside(&tablet, 3);
    third.now = tablet.now;
    [phone, tablet, third]
}

#[test]
fn a_message_that_one_device_sends_while_another_removes_it_comes_back() {
    let [phone, mut tablet, third] = offline_phone_and_two_new();
    delete(&mut tablet, alice(), ALICE, "1");
    let [tablet, phone] = sync_across(tablet, phone);
    let mut devices = [phone, tablet, third];
    settle(&mut devices);
    assert_all_show(&devices, "old");
}

#[test]
fn a_message_sent_while_a_device_that_read_of_the_deletion_removes_it_comes_back() {
    let [phone, mut tablet, mut third] = offline_phone_and_two_new();
    third.sync();
    delete(&mut tablet, alice(), ALICE, "1");
    tablet.sync();
    let [third, phone] = sync_across(third, phone);
    let mut devices = [phone, tablet, third];
    settle(&mut devices);
    assert_all_show(&devices, "old");
}

#[test]
fn a_message_sent_while_a_device_removes_a_later_copy_comes_back() {
    for is_deletion_last in [false, true] {
        let [phone, mut tablet, mut third] = offline_phone_and_two_new();
        let copy = third.store.entries();
        delete(&mut tablet, alice(), ALICE, "1");
        tablet.sync();
        third.sync();
        let mut entries = third.store.entries();
        entries.splice(0..0, copy);
        if !is_deletion_last {
            entries.reverse();
        }
        third.store.replace(entries);
        let [third, phone] = sync_across(third, phone);
        let mut devices = [phone, tablet, third];
        settle(&mut devices);
        assert_all_show(&devices, "old");
    }
}

/// One sync reads 700 entries of this store.
#[test]
fn a_deletion_removes_nothing_from_a_store_that_was_not_read_to_the_end() {
    let mut phone = Device::first();
    for n in 0..800 {
        phone.gets(BOB, member(BOB), &n.to_string(), "Bob's");
    }
    phone.gets_content(alice(), member(ALICE), "1", text_content("old"));
    phone.sync();
    let mut tablet = Device::beside(&phone, 2);
    tablet.now += 30 * DAY_MS;
    drop(phone);
    *tablet.store.fail_after.lock().unwrap() = Some(1);
    assert!(tablet.try_sync().is_err(), "it knows of the store");
    send_again(&mut tablet, "old");
    delete(&mut tablet, alice(), ALICE, "1");
    assert!(tablet.sync().more);
    while tablet.sync().more {}
    assert_all_show(&[tablet], "old");
}

#[test]
fn a_message_sent_again_after_its_deletion_stays_deleted_though_the_clock_went_back() {
    let mut phone = Device::first();
    phone.gets_content(alice(), member(ALICE), "1", text_content("old"));
    delete(&mut phone, alice(), ALICE, "1");
    phone.history = History::open_at(&phone.path, &[1; 32]).unwrap();
    phone.now -= 3 * DAY_MS;
    send_again(&mut phone, "new words");
    assert_eq!(texts(&phone, &alice()), ["-"]);
}

#[test]
fn a_late_deletion_undoes_no_deletion_in_time() {
    let mut devices = phone_and_tablet();
    devices[0].now = START + MINUTE;
    delete(&mut devices[0], alice(), ALICE, "1");
    send_again(&mut devices[1], "old");
    delete(&mut devices[1], alice(), ALICE, "1");
    settle(&mut devices);
    assert_all_show(&devices, "-");
}

#[test]
fn what_this_person_deletes_is_never_too_late() {
    let mut phone = Device::first();
    let me = phone.me();
    phone.gets_content(alice(), me, "1", text_content("mine"));
    phone.sync();
    let target = MessageRef::direct(me, "1");
    let late = HistoryFact::Deletion(DeletionFact {
        from: me,
        target,
        mine: true,
        recorded_at_ms: START + 30 * DAY_MS,
        place: None,
    });
    put_in_store(&phone, &late);
    phone.sync();
    assert_all_show(&[phone], "-");

    let mut devices = phone_and_tablet();
    let mut unaware = Device::beside(&devices[0], 3);
    unaware.now = devices[0].now;
    put_in_store(&unaware, &deletion(true, START + 30 * DAY_MS + 1));
    unaware.sync();
    put_in_store(&unaware, &deletion(false, START + 30 * DAY_MS));
    unaware.sync();
    devices[0].sync();
    assert_all_show(&devices[..1], "-");

    let mut devices = phone_and_tablet();
    let id = MessageRef::direct(member(ALICE), "1");
    devices[1].sync();
    devices[1].history.delete_for_me(&id).unwrap();
    send_again(&mut devices[1], "other words");
    delete(&mut devices[0], alice(), ALICE, "1");
    settle(&mut devices);
    for device in &devices {
        assert!(texts(device, &alice()).is_empty());
    }
}

#[test]
fn another_message_under_an_old_id_takes_the_place_of_neither() {
    for has_history in [true, false] {
        let mut devices = phone_and_tablet();
        if has_history {
            devices[1].sync();
        }
        send_again(&mut devices[1], "new words");
        edit(&mut devices[1], alice());
        delete(&mut devices[1], alice(), ALICE, "1");
        if !has_history {
            send_again(&mut devices[1], "new words");
        }
        settle(&mut devices);
        let new = devices[1].history.messages(&alice(), None, 9).unwrap();
        let expected = if has_history {
            vec!["old", "new words"]
        } else {
            vec!["old"]
        };
        for device in &devices {
            assert_eq!(texts(device, &alice()), expected);
        }
        assert_eq!(new[0].recorded_at_ms, START + 1_000);
    }
}

#[test]
fn words_received_before_the_old_message_keep_their_own_date() {
    let mut devices = phone_and_tablet();
    send_again(&mut devices[1], "new words");
    let received = devices[1].now;
    settle(&mut devices);
    for device in &devices {
        let shown = device.history.messages(&alice(), None, 9).unwrap();
        let shown: Vec<_> = shown
            .iter()
            .map(|message| (line(message), message.recorded_at_ms))
            .collect();
        let expected = [
            ("old".to_string(), START + 1_000),
            ("new words".into(), received),
        ];
        assert_eq!(shown, expected);
    }
}

#[test]
fn a_deletion_in_time_counts_on_a_device_that_had_no_message_yet() {
    let mut phone = Device::first();
    send_again(&mut phone, "old");
    let mut tablet = Device::beside(&phone, 2);
    delete(&mut tablet, alice(), ALICE, "1");
    let mut third = Device::beside(&phone, 3);
    third.now += 30 * DAY_MS;
    send_again(&mut third, "old");
    delete(&mut third, alice(), ALICE, "1");
    third.sync();
    tablet.keys.arrive();
    tablet.sync();
    let mut devices = [phone, tablet, third];
    settle(&mut devices);
    assert_all_show(&devices, "-");
}

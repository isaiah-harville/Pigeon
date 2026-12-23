// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Live changes that come before the message they are about, or while only
//! another device told of it.

use super::super::fact::HistoryFact;
use super::super::rows::DAY_MS;
use super::handover::{all, new_device};
use super::takeover::lie;
use super::told::{HER_TABLET, alice, delete, edit, texts, told};
use super::*;

fn waiting(device: &Device) -> i64 {
    let count = "SELECT count(*) FROM pending";
    let db = &device.history.db;
    db.query_row(count, [], |row| row.get(0)).unwrap()
}

/// The phone has a message from Alice of `age_ms` ago, and the tablet is new.
fn phone_and_tablet(age_ms: i64) -> [Device; 2] {
    let mut phone = Device::first();
    phone.gets_content(alice(), member(ALICE), "1", text_content("old"));
    phone.now += age_ms;
    let mut tablet = Device::beside(&phone, 2);
    tablet.now = phone.now;
    [phone, tablet]
}

fn hand_over(devices: &mut [Device; 2]) {
    let [phone, tablet] = devices;
    all(phone, tablet);
}

#[test]
fn a_late_change_that_comes_before_the_message_is_refused() {
    for is_told_first in [false, true] {
        let mut devices = phone_and_tablet(30 * DAY_MS);
        edit(&mut devices[1], alice());
        delete(&mut devices[1], alice(), ALICE, "1");
        if is_told_first {
            hand_over(&mut devices);
            assert_eq!(texts(&devices[1], &alice()), ["old"]);
        }
        settle(&mut devices);
        for device in &devices {
            assert_eq!(texts(device, &alice()), ["old"]);
        }
    }
}

#[test]
fn a_change_in_time_that_comes_before_the_message_is_made() {
    for is_told_first in [false, true] {
        let mut devices = phone_and_tablet(MINUTE);
        edit(&mut devices[1], alice());
        if is_told_first {
            hand_over(&mut devices);
            assert_eq!(texts(&devices[1], &alice()), ["edited"]);
        }
        settle(&mut devices);
        for device in &devices {
            assert_eq!(texts(device, &alice()), ["edited"]);
        }

        let mut devices = phone_and_tablet(MINUTE);
        delete(&mut devices[1], alice(), ALICE, "1");
        if is_told_first {
            hand_over(&mut devices);
        }
        assert!(texts(&devices[1], &alice()).is_empty());
        settle(&mut devices);
        for device in &devices {
            assert_eq!(texts(device, &alice()), ["-"]);
        }
    }
}

#[test]
fn a_deleted_message_leaves_no_text_of_its_edits_behind() {
    let mut tablet = new_device(START);
    let honest = Device::first();
    let message = || told(alice(), HER_TABLET, "1", START);
    lie(&mut tablet, &honest, vec![message()]);
    edit(&mut tablet, alice());
    assert_eq!(
        waiting(&tablet),
        2,
        "for her tablet's message or her phone's"
    );
    delete(&mut tablet, alice(), ALICE, "1");
    let changes = tablet.history.change(|merge| {
        let mut changes = Vec::new();
        for sender in [ALICE, HER_TABLET] {
            let message = MessageRef::direct(member(sender), "1").fact_id();
            changes.extend(merge.rows.pending(message)?);
        }
        Ok(changes)
    });
    for pending in changes.unwrap() {
        assert!(matches!(pending.change, HistoryFact::Deletion(_)));
    }

    let mut tablet = new_device(START);
    lie(&mut tablet, &honest, vec![message()]);
    edit(&mut tablet, alice());
    let id = MessageRef::direct(member(HER_TABLET), "1");
    tablet.history.delete_for_me(&id).unwrap();
    assert_eq!(waiting(&tablet), 0);
}

#[test]
fn an_edit_of_a_deleted_message_is_not_kept() {
    let id = MessageRef::direct(member(ALICE), "1");
    for is_only_for_me in [false, true] {
        let mut phone = Device::first();
        phone.gets_content(alice(), member(ALICE), "1", text_content("old"));
        if is_only_for_me {
            phone.history.delete_for_me(&id).unwrap();
        } else {
            delete(&mut phone, alice(), ALICE, "1");
        }
        edit(&mut phone, alice());
        assert_eq!(waiting(&phone), 0);
    }
}

#[test]
fn a_late_edit_goes_with_the_message_that_a_deletion_in_time_takes() {
    let mut phone = Device::first();
    phone.gets_content(alice(), member(HER_TABLET), "1", text_content("old"));
    phone.sync();
    let mut tablet = Device::beside(&phone, 2);
    tablet.now = phone.now + 60 * MINUTE;
    let long_ago = told(alice(), HER_TABLET, "1", START - 30 * DAY_MS);
    lie(&mut tablet, &Device::first(), vec![long_ago]);
    edit(&mut tablet, alice());
    delete(&mut tablet, alice(), ALICE, "1");
    assert_eq!(texts(&tablet, &alice()), ["told"]);
    tablet.sync();
    assert_eq!(texts(&tablet, &alice()), ["-"]);
    assert_eq!(waiting(&tablet), 0);
}

#[test]
fn only_so_many_changes_of_one_device_wait_for_one_message() {
    let mut tablet = new_device(START);
    lie(
        &mut tablet,
        &Device::first(),
        vec![told(alice(), ALICE, "1", START)],
    );
    for n in 0..105 {
        let by = tablet.author(member(HER_TABLET));
        tablet.observe(Observed::Edit {
            conversation: alice(),
            by,
            edit_id: n.to_string(),
            message_id: "1".into(),
            text: "spam".into(),
        });
    }
    let full = waiting(&tablet);
    assert_eq!(full, 200, "for her phone's message or her tablet's");
    edit(&mut tablet, alice());
    assert!(waiting(&tablet) > full, "each device has its own room");
    delete(&mut tablet, alice(), HER_TABLET, "1");
    assert!(texts(&tablet, &alice()).is_empty(), "a deletion finds room");
}

#[test]
fn changes_that_wait_for_messages_nobody_has_are_bounded() {
    let mut tablet = new_device(START);
    let change = |n: u32, by: Author| {
        let (conversation, message_id) = (alice(), n.to_string());
        let edit = Observed::Edit {
            conversation,
            by,
            edit_id: "e".into(),
            message_id: message_id.clone(),
            text: "spam".into(),
        };
        let deletion = Observed::Deletion {
            conversation,
            by,
            message_id,
        };
        [edit, deletion]
    };
    let [hers, mine] = [member(ALICE), tablet.me()].map(|device| tablet.author(device));
    let observe = |tablet: &mut Device, by, numbers: std::ops::Range<u32>| {
        let all = numbers.flat_map(|n| change(n, by)).collect();
        tablet.history.record(all, None, START).unwrap();
        waiting(tablet)
    };
    assert_eq!(observe(&mut tablet, hers, 0..10_050), 1_000 + 10_000);
    let more = observe(&mut tablet, mine, 0..1) - 11_000;
    assert_eq!(more, 2, "the user's own always find room");
}

#[test]
fn a_waiting_edit_goes_with_the_message_that_another_device_of_hers_sent() {
    let id = MessageRef::direct(member(HER_TABLET), "1");
    for is_only_for_me in [true, false] {
        let mut tablet = new_device(START);
        edit(&mut tablet, alice());
        tablet.gets_content(chat_with(BOB), member(BOB), "1", text_content("Bob's"));
        let bobs = MessageRef::direct(member(BOB), "1");
        tablet.history.delete_for_me(&bobs).unwrap();
        assert_eq!(waiting(&tablet), 1, "Bob's is another message");
        tablet.gets_content(alice(), member(HER_TABLET), "1", text_content("old"));
        if is_only_for_me {
            tablet.history.delete_for_me(&id).unwrap();
        } else {
            delete(&mut tablet, alice(), HER_TABLET, "1");
        }
        assert_eq!(waiting(&tablet), 0);
    }
}

#[test]
fn a_change_refused_for_one_message_still_waits_for_the_other() {
    let mut tablet = new_device(START);
    lie(
        &mut tablet,
        &Device::first(),
        vec![told(alice(), HER_TABLET, "1", START)],
    );
    edit(&mut tablet, alice());
    assert_eq!(waiting(&tablet), 2);
    tablet.gets_content(
        Conversation::Direct(PersonId::Device(member(BOB))),
        member(HER_TABLET),
        "1",
        text_content("another chat"),
    );
    assert_eq!(waiting(&tablet), 1);
    tablet.gets_content(alice(), member(ALICE), "1", text_content("old"));
    assert_eq!(texts(&tablet, &alice()), ["edited"]);
    assert_eq!(waiting(&tablet), 0);
}

#[test]
fn deleting_all_history_forgets_changes_that_wait() {
    let mut tablet = new_device(START);
    edit(&mut tablet, alice());
    assert_eq!(waiting(&tablet), 1);
    let now = tablet.now;
    tablet.history.delete_all(now).unwrap();
    assert_eq!(waiting(&tablet), 0);
}

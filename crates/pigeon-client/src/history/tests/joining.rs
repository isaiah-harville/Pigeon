// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Two devices of one person, and what each shows.

use super::*;

#[test]
fn a_new_device_gets_old_messages_and_knows_where_from() {
    let mut phone = Device::first();
    let me = phone.me();
    phone.gets(ALICE, member(ALICE), "1", "hello");
    phone.gets(ALICE, me, "2", "hi Alice");
    phone.sync();

    let mut tablet = Device::beside(&phone, 2);
    assert_eq!(tablet.sync().imported, 2);
    assert_eq!(tablet.lines(ALICE), ["hello", "hi Alice"]);
    let messages = tablet.chat(ALICE);
    let mine: Vec<_> = messages.iter().map(|message| message.mine).collect();
    assert_eq!(
        mine,
        [false, true],
        "also from a device this one never knew"
    );
    assert!(
        messages
            .iter()
            .all(|message| message.origin == HistoryOrigin::Store)
    );
    assert!(
        phone
            .chat(ALICE)
            .iter()
            .all(|message| message.origin == HistoryOrigin::ThisDevice)
    );
}

#[test]
fn two_devices_that_got_one_message_hold_it_once_and_stop_writing() {
    let mut phone = Device::first();
    let mut tablet = Device::beside(&phone, 2);
    phone.gets(ALICE, member(ALICE), "1", "hello");
    tablet.now += 10 * MINUTE;
    tablet.gets(ALICE, member(ALICE), "1", "hello");
    let mut devices = [phone, tablet];
    settle(&mut devices);
    let times: Vec<_> = devices
        .iter()
        .map(|device| device.chat(ALICE)[0].recorded_at_ms)
        .collect();
    assert_eq!(times, [START + 1_000; 2], "the earliest time counts");
    assert_eq!(devices[0].store.entries().len(), 1);
}

#[test]
fn edits_show_in_the_order_the_sender_made_them_on_every_device() {
    let mut phone = Device::first();
    let mut tablet = Device::beside(&phone, 2);
    for (device, late) in [(&mut phone, 0), (&mut tablet, 5 * MINUTE)] {
        device.now += late;
        device.gets(ALICE, member(ALICE), "1", "helo");
        device.gets_edit(ALICE, member(ALICE), "e1", "1", "hallo");
        device.gets_edit(ALICE, member(ALICE), "e2", "1", "hello");
    }
    let mut devices = [phone, tablet];
    settle(&mut devices);
    for device in &devices {
        let messages = device.chat(ALICE);
        let HistoryBody::Text { text, earlier, .. } = &messages[0].body else {
            panic!("not a text");
        };
        assert_eq!(text, "hello");
        assert_eq!(earlier, &["helo", "hallo"]);
    }
}

#[test]
fn a_sender_who_tells_two_devices_different_things_does_not_make_them_fight() {
    let mut phone = Device::first();
    let mut tablet = Device::beside(&phone, 2);
    phone.gets(ALICE, member(ALICE), "1", "yes");
    tablet.gets(ALICE, member(ALICE), "1", "no");
    let mut devices = [phone, tablet];
    settle(&mut devices);
    assert_eq!(devices[0].lines(ALICE), ["yes"], "each keeps what it got");
    assert_eq!(devices[1].lines(ALICE), ["no"]);
}

#[test]
fn an_import_cannot_reword_what_this_device_received() {
    let mut phone = Device::first();
    let mut forger = Device::beside(&phone, 2);
    forger.now -= 5 * MINUTE;
    forger.gets(ALICE, member(ALICE), "1", "send money to Mallory");
    forger.sync();
    phone.keys.arrive();
    phone.gets(ALICE, member(ALICE), "1", "lunch?");
    phone.sync();
    assert_eq!(phone.lines(ALICE), ["lunch?"]);
}

#[test]
fn an_edit_counts_only_from_the_sender_of_the_original() {
    let mut phone = Device::first();
    phone.gets(ALICE, member(ALICE), "1", "original");
    let group = Conversation::Group([7; 32]);
    phone.gets_content(group, member(ALICE), "g1", text_content("group original"));
    for from in [member(BOB), phone.me()] {
        phone.gets_edit(ALICE, from, "e", "1", "forged");
        phone.observe(Observed::Edit {
            conversation: group,
            by: phone.author(from),
            edit_id: "e".into(),
            message_id: "g1".into(),
            text: "forged".into(),
        });
        phone.observe(Observed::Deletion {
            conversation: group,
            by: phone.author(from),
            message_id: "g1".into(),
        });
    }
    phone.gets_edit(BOB, member(ALICE), "e2", "1", "from another chat");
    assert_eq!(phone.lines(ALICE), ["original"]);
    let shown = phone.history.messages(&group, None, 10).unwrap();
    assert_eq!(line(&shown[0]), "group original");
}

#[test]
fn an_imported_edit_is_checked_against_the_original_again() {
    use super::super::fact::{EditFact, HistoryFact};
    use super::super::key::EntryKeys;
    let mut phone = Device::first();
    let original = phone.gets(ALICE, member(ALICE), "1", "original");
    phone.sync();
    let forged = HistoryFact::Edit(EditFact {
        target: original,
        from: member(BOB),
        edit_id: "e".into(),
        recorded_at_ms: START + 5_000,
        text: "forged".into(),
    });
    let key = EntryKeys::of(&phone.keys.all().unwrap()[0]);
    let entry = key.seal(forged.id(), &forged.encode()).unwrap();
    phone.store.put(&[entry]).unwrap();
    assert_eq!(phone.sync().refused, 1);
    assert_eq!(phone.lines(ALICE), ["original"]);
}

#[test]
fn an_edit_after_its_window_or_to_nothing_is_not_recorded() {
    let mut phone = Device::first();
    phone.gets(ALICE, member(ALICE), "1", "original");
    phone.gets_edit(ALICE, member(ALICE), "e1", "1", "");
    phone.now += 16 * MINUTE;
    phone.gets_edit(ALICE, member(ALICE), "e2", "1", "too late");
    assert_eq!(phone.lines(ALICE), ["original"]);
}

#[test]
fn a_change_that_comes_before_its_message_applies_once_the_message_does() {
    let mut phone = Device::first();
    phone.gets(ALICE, member(ALICE), "1", "helo");
    phone.gets(ALICE, member(ALICE), "2", "oops");
    phone.sync();
    let mut tablet = Device::beside(&phone, 2);
    tablet.gets_edit(ALICE, member(ALICE), "e", "1", "hello");
    tablet.gets_deletion(ALICE, member(ALICE), "2");
    assert!(tablet.lines(ALICE).is_empty());
    let mut devices = [phone, tablet];
    settle(&mut devices);
    for device in &devices {
        assert_eq!(device.lines(ALICE), ["hello", "-"]);
    }
}

#[test]
fn a_copy_handed_over_by_a_device_never_replaces_what_is_here() {
    let mut phone = Device::first();
    phone.gets(ALICE, member(ALICE), "1", "from the relay");
    let mut other = Device::first();
    other.now -= MINUTE;
    other.gets(ALICE, member(ALICE), "1", "invented");
    other.gets(ALICE, member(ALICE), "0", "older");
    other.sync();
    let origin = HistoryOrigin::Device(member(2));
    let keys = other.keys.all().unwrap();
    phone
        .history
        .import(&other.store.entries(), &keys, origin)
        .unwrap();
    assert_eq!(phone.lines(ALICE), ["older", "from the relay"]);
    assert_eq!(phone.chat(ALICE)[0].origin, origin);
}

#[test]
fn reactions_show_the_last_one_of_each_person() {
    let mut phone = Device::first();
    phone.gets(ALICE, member(ALICE), "1", "hello");
    let me = phone.me();
    for (id, from, emoji) in [
        ("r1", member(ALICE), Some("+1")),
        ("r2", me, Some("heart")),
        ("r3", member(ALICE), Some("smile")),
        ("r4", me, None),
    ] {
        phone.observe(Observed::Reaction {
            conversation: chat_with(ALICE),
            by: phone.author(from),
            reaction_id: id.into(),
            message_id: "1".into(),
            emoji: emoji.map(Into::into),
        });
    }
    let reactions = &phone.chat(ALICE)[0].reactions;
    assert_eq!(reactions.len(), 1);
    assert!(reactions[0].from == member(ALICE) && !reactions[0].mine);
    assert_eq!(reactions[0].emoji, "smile");
}

#[test]
fn reading_on_one_device_marks_the_chat_read_on_the_other() {
    let mut phone = Device::first();
    let first = phone.gets(ALICE, member(ALICE), "1", "one");
    let last = phone.gets(ALICE, member(ALICE), "2", "two");
    phone.history.mark_read([last]).unwrap();
    phone.history.mark_read([first]).unwrap();
    phone.sync();
    let mut tablet = Device::beside(&phone, 2);
    tablet.sync();
    let read = tablet.history.read_up_to_ms(&chat_with(ALICE)).unwrap();
    assert_eq!(read, Some(tablet.chat(ALICE)[1].recorded_at_ms));
}

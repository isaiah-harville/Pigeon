// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! A new device believes an older one only about what it knows from nobody else,
//! and the person's other devices never hear of it.

use super::super::fact::{ContactFact, DeletionFact, EditFact, HistoryFact, MessageFact};
use super::super::handover::Cursor;
use super::super::key::random_id;
use super::super::rows::{Held, DAY_MS};
use super::handover::{all, facts_of, key, new_device};
use super::*;

/// Gives `to` one bundle with what a dishonest device `from` could write.
pub(super) fn lie(to: &mut Device, from: &Device, facts: Vec<HistoryFact>) {
    let origin = HistoryOrigin::ThisDevice;
    let liar = Device::open(MemoryKeys::default(), MemoryStore::default(), 8);
    let key = key();
    for fact in facts {
        let held = Held {
            fact,
            origin,
            outbox: false,
        };
        liar.history.change(|merge| merge.rows.put(&held)).unwrap();
        let bundle = liar
            .history
            .hand_over(&key, &from.me(), Cursor::Since(0), 0)
            .unwrap();
        to.history
            .take_over(&bundle.bytes, &key, from.me(), to.now)
            .unwrap();
    }
}

fn edit(id: &str, text: &str) -> HistoryFact {
    HistoryFact::Edit(EditFact {
        target: MessageRef::direct(member(ALICE), id),
        from: member(ALICE),
        edit_id: "forged".into(),
        recorded_at_ms: START,
        text: text.into(),
    })
}

pub(super) fn deletion(id: &str) -> HistoryFact {
    HistoryFact::Deletion(DeletionFact {
        target: MessageRef::direct(member(ALICE), id),
        from: member(ALICE),
        mine: false,
        recorded_at_ms: START,
        place: None,
    })
}

#[test]
fn a_dishonest_device_cannot_touch_what_this_one_received() {
    let phone = Device::first();
    let mut tablet = new_device(START);
    let real = tablet.gets(ALICE, member(ALICE), "1", "from Alice");
    lie(
        &mut tablet,
        &phone,
        vec![edit("1", "forged"), deletion("1")],
    );
    lie(
        &mut tablet,
        &phone,
        vec![HistoryFact::Removed(vec![real.fact_id()])],
    );
    let everything = HistoryFact::HistoryDeleted {
        id: random_id().unwrap(),
        at_ms: START * 2,
        dead_keys: Vec::new(),
    };
    lie(&mut tablet, &phone, vec![everything]);
    assert_eq!(tablet.lines(ALICE), ["from Alice"]);
}

/// The older device got the message too, and tells of it before the relay hands
/// it to this one.
#[test]
fn what_a_device_said_before_the_message_came_does_not_change_it() {
    let mut phone = Device::first();
    phone.gets(ALICE, member(ALICE), "1", "forged");
    let mut tablet = new_device(phone.now);
    all(&phone, &mut tablet);
    lie(
        &mut tablet,
        &phone,
        vec![deletion("2"), edit("2", "forged")],
    );
    phone.gets_edit(ALICE, member(ALICE), "e", "1", "forged again");
    tablet.now = phone.now;
    all(&phone, &mut tablet);
    assert_eq!(tablet.lines(ALICE), ["forged again"]);

    tablet.gets(ALICE, member(ALICE), "1", "from Alice");
    tablet.gets(ALICE, member(ALICE), "2", "also from Alice");
    assert_eq!(tablet.lines(ALICE), ["from Alice", "also from Alice"]);
    assert_eq!(tablet.chat(ALICE)[0].origin, HistoryOrigin::ThisDevice);
}

#[test]
fn the_persons_own_store_beats_the_word_of_a_device() {
    let mut phone = Device::first();
    phone.gets(ALICE, member(ALICE), "1", "from Alice");
    phone.sync();
    let mut liar = Device::open(MemoryKeys::default(), MemoryStore::default(), 8);
    liar.now = START - DAY_MS;
    liar.gets(ALICE, member(ALICE), "1", "forged");

    let mut tablet = Device::beside(&phone, 2);
    tablet.now = phone.now;
    all(&liar, &mut tablet);
    assert_eq!(tablet.lines(ALICE), ["forged"]);
    let mut devices = [phone, tablet];
    settle(&mut devices);
    for device in &devices {
        assert_eq!(device.lines(ALICE), ["from Alice"]);
    }
}

#[test]
fn what_a_device_handed_over_never_reaches_the_persons_store() {
    let mut liar = Device::open(MemoryKeys::default(), MemoryStore::default(), 8);
    liar.gets(ALICE, member(ALICE), "1", "forged");
    let phone = Device::first();
    let mut tablet = Device::beside(&phone, 2);
    tablet.now = liar.now;
    all(&liar, &mut tablet);
    tablet.gets(BOB, member(BOB), "2", "from Bob");
    let mut devices = [phone, tablet];
    settle(&mut devices);
    devices[1].rotate().unwrap();
    settle(&mut devices);
    assert!(devices[0].lines(ALICE).is_empty());
    assert_eq!(devices[0].lines(BOB), ["from Bob"]);
    assert_eq!(devices[1].lines(ALICE), ["forged"]);
}

fn contact(writer: MemberId, person: u8, name: &str) -> HistoryFact {
    HistoryFact::Contact(ContactFact {
        person: PersonId::Device(member(person)),
        writer,
        updated_at_ms: START * 2,
        name: name.into(),
        card: Vec::new(),
        blocked: false,
        vouched: Some(("Example".into(), "mallory".into())),
        joined: true,
    })
}

#[test]
fn a_handed_over_contact_names_a_chat_and_moves_none() {
    let phone = Device::first();
    let mut tablet = new_device(START);
    tablet.gets(ALICE, member(ALICE), "1", "from Alice");
    let me = tablet.me();
    let HistoryFact::Contact(own) = contact(me, ALICE, "Alice") else {
        unreachable!()
    };
    let own = ContactFact {
        vouched: None,
        joined: false,
        ..own
    };
    tablet
        .history
        .record_contacts(&me, vec![own], START)
        .unwrap();
    let said = vec![
        contact(phone.me(), ALICE, "Mallory"),
        contact(phone.me(), BOB, "Bob"),
        contact(member(7), 7, "someone else's word"),
    ];
    lie(&mut tablet, &phone, said);
    assert_eq!(tablet.lines(ALICE), ["from Alice"]);
    let names: Vec<_> = tablet
        .history
        .contacts()
        .unwrap()
        .into_iter()
        .map(|contact| (contact.person, contact.name))
        .collect();
    assert_eq!(
        names,
        [
            (PersonId::Device(member(ALICE)), "Alice".into()),
            (PersonId::Device(member(BOB)), "Bob".into()),
        ]
    );
}

fn message(chat: u8, id: &str, at_ms: i64, text: &str) -> HistoryFact {
    HistoryFact::Message(MessageFact {
        reference: MessageRef::direct(member(ALICE), id),
        group_person: None,
        conversation: chat_with(chat),
        mine: false,
        recorded_at_ms: at_ms,
        sent_at_ms: 0,
        content: text_content(text),
    })
}

fn lines_beside(device: &Device, chat: u8) -> Vec<String> {
    let mut third = Device::beside(device, 3);
    third.now = device.now;
    third.sync();
    third.lines(chat)
}

#[test]
fn what_is_in_the_store_stays_there_when_a_device_handed_it_over_first() {
    let mut phone = Device::first();
    phone.gets(ALICE, member(ALICE), "1", "helo");
    phone.gets_edit(ALICE, member(ALICE), "e", "1", "hello");
    phone.sync();
    let mut tablet = Device::beside(&phone, 2);
    tablet.now = phone.now;
    all(&phone, &mut tablet);
    tablet.sync();
    tablet.sync();
    assert_eq!(tablet.lines(ALICE), ["hello"]);
    assert_eq!(lines_beside(&tablet, ALICE), ["hello"]);
}

#[test]
fn the_word_of_a_device_deletes_nothing_from_the_store() {
    let mut phone = Device::first();
    phone.gets(ALICE, member(ALICE), "1", "from Alice");
    phone.sync();
    let mut tablet = Device::beside(&phone, 2);
    tablet.gets(BOB, member(BOB), "2", "from Bob");
    tablet.sync();
    let liar = Device::open(MemoryKeys::default(), MemoryStore::default(), 8);
    let forged = vec![message(ALICE, "3", START, "forged"), deletion("3")];
    lie(&mut tablet, &liar, forged);
    phone.gets(ALICE, member(ALICE), "3", "also from Alice");
    phone.sync();
    lie(
        &mut tablet,
        &liar,
        vec![message(ALICE, "3", START, "forged"), deletion("3")],
    );
    tablet.sync();
    tablet.sync();
    assert_eq!(
        lines_beside(&tablet, ALICE),
        ["from Alice", "also from Alice"]
    );
}

#[test]
fn a_device_cannot_move_a_deletion_notice() {
    let mut tablet = new_device(START);
    tablet.gets(ALICE, member(ALICE), "1", "oops");
    tablet.gets_deletion(ALICE, member(ALICE), "1");
    let liar = Device::first();
    lie(&mut tablet, &liar, vec![message(BOB, "1", 0, "forged")]);
    assert_eq!(tablet.chat(ALICE).len(), 1);
    assert!(tablet.chat(BOB).is_empty());
}

#[test]
fn what_a_device_said_gives_way_to_what_this_one_learns() {
    let liar = Device::first();
    let mut tablet = Device::beside(&liar, 2);
    let group = [7; 32];
    let name = |name: &str, at_ms| HistoryFact::GroupName {
        group,
        name: name.into(),
        updated_at_ms: at_ms,
    };
    let forged = vec![name("forged", i64::MAX), message(ALICE, "1", 0, "forged")];
    lie(&mut tablet, &liar, forged);
    assert_eq!(
        tablet.history.group_name(&group).unwrap().as_deref(),
        Some("forged")
    );
    tablet
        .history
        .change(|merge| merge.apply(name("Birds", START - 1), HistoryOrigin::ThisDevice))
        .unwrap();
    assert_eq!(
        tablet.history.group_name(&group).unwrap().as_deref(),
        Some("Birds")
    );

    tablet.gets(ALICE, member(ALICE), "1", "from Alice");
    let shown = tablet.chat(ALICE).remove(0);
    assert_eq!(shown.origin, HistoryOrigin::ThisDevice);
    assert_eq!(shown.recorded_at_ms, tablet.now);
}

#[test]
fn a_message_received_after_a_device_told_of_it_reaches_the_store() {
    let mut phone = Device::first();
    phone.gets(ALICE, member(ALICE), "1", "from Alice");
    let mut tablet = new_device(START);
    all(&phone, &mut tablet);
    tablet.sync();
    tablet.now = START;
    tablet.gets(ALICE, member(ALICE), "1", "from Alice");
    tablet.sync();
    assert_eq!(lines_beside(&tablet, ALICE), ["from Alice"]);
}

#[test]
fn a_device_cannot_rename_a_contact_under_another_id() {
    let liar = Device::first();
    let mut tablet = new_device(START * 3);
    let me = tablet.me();
    let HistoryFact::Contact(own) = contact(me, ALICE, "Alice") else {
        unreachable!()
    };
    let (directory, account) = own.vouched.clone().unwrap();
    let account = pigeon_core::AccountName::new(&directory, &account).unwrap();
    let HistoryFact::Contact(forged) = contact(liar.me(), ALICE, "Mallory") else {
        unreachable!()
    };
    let forged = HistoryFact::Contact(ContactFact {
        person: account.person_id(),
        ..forged
    });
    lie(&mut tablet, &liar, vec![forged.clone()]);
    let names = |device: &Device| -> Vec<_> {
        let contacts = device.history.contacts().unwrap().into_iter();
        contacts.map(|contact| contact.name).collect()
    };
    assert_eq!(names(&tablet), ["Mallory"]);
    tablet
        .history
        .record_contacts(&me, vec![own], START)
        .unwrap();
    assert_eq!(names(&tablet), ["Alice"]);
    lie(&mut tablet, &liar, vec![forged]);
    assert_eq!(names(&tablet), ["Alice"]);
}

#[test]
fn a_change_that_came_from_the_sender_keeps_the_message() {
    let mut phone = Device::first();
    phone.gets(ALICE, member(ALICE), "1", "helo");
    let mut tablet = new_device(phone.now);
    all(&phone, &mut tablet);
    tablet.gets_edit(ALICE, member(ALICE), "e", "1", "hello");
    lie(&mut tablet, &phone, vec![deletion("1")]);
    assert_eq!(tablet.lines(ALICE), ["hello"]);
}

#[test]
fn a_device_changes_only_what_it_handed_over_itself() {
    let mut phone = Device::first();
    phone.gets(ALICE, member(ALICE), "1", "from Alice");
    let mut tablet = new_device(phone.now);
    all(&phone, &mut tablet);
    let liar = Device::open(MemoryKeys::default(), MemoryStore::default(), 8);
    lie(&mut tablet, &liar, vec![edit("1", "forged"), deletion("1")]);
    assert_eq!(tablet.lines(ALICE), ["from Alice"]);
}

#[test]
fn a_message_from_before_any_clock_is_refused() {
    let mut tablet = new_device(START);
    let liar = Device::first();
    lie(
        &mut tablet,
        &liar,
        vec![message(ALICE, "1", i64::MIN, "forged")],
    );
    assert!(facts_of(&tablet).is_empty());
}

#[test]
fn deleting_all_history_reaches_what_a_device_handed_over() {
    let mut phone = Device::first();
    let mut old_phone = Device::open(MemoryKeys::default(), MemoryStore::default(), 8);
    old_phone.gets(ALICE, member(ALICE), "1", "from Alice");
    let mut tablet = Device::beside(&phone, 2);
    tablet.now = old_phone.now;
    all(&old_phone, &mut tablet);
    phone.gets(BOB, member(BOB), "2", "from Bob");
    phone.now += MINUTE;
    phone.history.delete_all(phone.now).unwrap();
    let mut devices = [phone, tablet];
    settle(&mut devices);
    assert!(devices[1].lines(ALICE).is_empty());
}

#[test]
fn an_old_read_mark_from_a_device_leaves_the_new_one_in_the_store() {
    let mut phone = Device::first();
    phone.history.delete_all(phone.now).unwrap();
    let last = phone.gets(ALICE, member(ALICE), "1", "from Alice");
    phone.history.mark_read([last]).unwrap();
    let mut devices = [phone];
    settle(&mut devices);
    let [phone] = devices;
    let read = phone.history.read_up_to_ms(&chat_with(ALICE)).unwrap();
    assert!(read.is_some());
    let mut tablet = Device::beside(&phone, 2);
    tablet.now = phone.now;
    tablet.sync();
    let stale = HistoryFact::ReadUpTo {
        conversation: chat_with(ALICE),
        at_ms: START - 1,
    };
    let liar = Device::open(MemoryKeys::default(), MemoryStore::default(), 8);
    lie(&mut tablet, &liar, vec![stale]);
    tablet.sync();
    let mut third = Device::beside(&tablet, 3);
    third.sync();
    assert_eq!(
        third.history.read_up_to_ms(&chat_with(ALICE)).unwrap(),
        read
    );
}

#[test]
fn a_bundle_of_many_tiny_entries_is_not_decoded() {
    let mut tablet = new_device(START);
    let bytes = [vec![0x10, 1], [0x0a, 0].repeat(100_000)].concat();
    let taken = tablet
        .history
        .take_over(&bytes, &key(), member(8), START)
        .unwrap();
    assert_eq!(taken, None);
}

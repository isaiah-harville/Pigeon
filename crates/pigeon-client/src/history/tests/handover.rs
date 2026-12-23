// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! An older device hands its history to a new one, which believes it only about
//! messages it did not get itself.

use super::super::fact::{ContactFact, FactId, HistoryFact};
use super::super::handover::Cursor;
use super::super::key::{random_id, EntryKeys};
use super::super::rows::{Held, DAY_MS};
use super::*;

const START_OVER: Cursor = Cursor::Registers(None);

fn key() -> HistoryKey {
    HistoryKey::generate(None, START).unwrap()
}

/// Hands over everything from `cursor`, and returns how many bundles it took.
fn hand_over(from: &Device, to: &mut Device, cursor: Cursor, since: i64) -> usize {
    let key = key();
    let mut cursor = cursor;
    for count in 1.. {
        let bundle = from
            .history
            .hand_over(&key, &from.me(), cursor, since)
            .unwrap();
        let taken = to
            .history
            .take_over(&bundle.bytes, &key, from.me(), to.now)
            .unwrap();
        assert_eq!(taken, Some(bundle.messages));
        cursor = bundle.next;
        if bundle.is_last {
            return count;
        }
    }
    unreachable!()
}

fn all(from: &Device, to: &mut Device) -> usize {
    let since = from.history.newest_row().unwrap();
    hand_over(from, to, START_OVER, since)
}

/// A new device of the same person. Its clock is at `now`.
fn new_device(now: i64) -> Device {
    let mut device = Device::open(MemoryKeys::default(), MemoryStore::default(), 9);
    device.now = now;
    device
}

/// Gives `to` one bundle with what a dishonest device `from` could write.
fn lie(to: &mut Device, from: &Device, facts: Vec<HistoryFact>) {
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

fn facts_of(device: &Device) -> Vec<HistoryFact> {
    let mut facts = Vec::new();
    let collect = |held: Held| facts.push(held.fact);
    device.history.rows().each(collect).unwrap();
    facts
}

#[test]
fn a_new_device_shows_what_the_older_one_shows() {
    let mut phone = Device::first();
    phone.gets(ALICE, member(ALICE), "1", "helo");
    phone.gets_edit(ALICE, member(ALICE), "e", "1", "hello");
    phone.gets(ALICE, member(ALICE), "2", "oops");
    phone.gets_deletion(ALICE, member(ALICE), "2");
    let mine = phone.me();
    phone.gets(ALICE, mine, "3", "hi");
    phone.now += 3 * DAY_MS;
    let last = phone.gets(BOB, member(BOB), "4", "later");
    phone.history.mark_read([last]).unwrap();

    let mut tablet = new_device(phone.now);
    all(&phone, &mut tablet);
    assert_eq!(tablet.lines(ALICE), ["hello", "hi"]);
    assert!(tablet.chat(ALICE)[1].mine);
    assert_eq!(tablet.lines(BOB), ["later"]);
    assert_eq!(tablet.chat(BOB)[0].origin, HistoryOrigin::Device(mine));
    assert_eq!(
        tablet.history.read_up_to_ms(&chat_with(BOB)).unwrap(),
        phone.history.read_up_to_ms(&chat_with(BOB)).unwrap()
    );
}

#[test]
fn a_long_history_goes_newest_first_in_bundles_and_again_changes_nothing() {
    let mut phone = Device::first();
    let long = "x".repeat(60 * 1024);
    for n in 0..40 {
        phone.now += DAY_MS / 4;
        phone.gets(ALICE, member(ALICE), &n.to_string(), &format!("{n} {long}"));
    }
    let since = phone.history.newest_row().unwrap();
    let mut tablet = new_device(phone.now);
    let key = key();
    let first = phone
        .history
        .hand_over(&key, &phone.me(), START_OVER, since)
        .unwrap();
    assert!(!first.is_last && first.bytes.len() < 1024 * 1024);
    let from = phone.me();
    for _ in 0..2 {
        tablet
            .history
            .take_over(&first.bytes, &key, from, tablet.now)
            .unwrap();
    }
    let got = tablet.lines(ALICE);
    assert_eq!(got.len() as u64, first.messages, "each once");
    assert!(got.last().unwrap().starts_with("39 "));

    assert!(hand_over(&phone, &mut tablet, first.next, since) > 1);
    assert_eq!(tablet.lines(ALICE), phone.lines(ALICE));
    let before = facts_of(&tablet).len();
    all(&phone, &mut tablet);
    assert_eq!(facts_of(&tablet).len(), before);
}

#[test]
fn nothing_of_an_ephemeral_chat_is_handed_over() {
    let mut phone = Device::first();
    let read = phone.gets(ALICE, member(ALICE), "1", "before");
    phone.history.mark_read([read]).unwrap();
    phone.gets(BOB, member(BOB), "2", "kept");
    phone.observe(Observed::Ephemeral {
        conversation: chat_with(ALICE),
        on: true,
    });
    phone.gets_deletion(ALICE, member(ALICE), "1");
    let mut tablet = new_device(phone.now);
    all(&phone, &mut tablet);
    assert_eq!(tablet.lines(BOB), ["kept"]);
    assert_eq!(facts_of(&tablet).len(), 1, "only Bob's message");
}

#[test]
fn a_chat_that_is_ephemeral_on_the_new_device_takes_nothing() {
    let mut phone = Device::first();
    phone.gets(ALICE, member(ALICE), "1", "before");
    let mut tablet = new_device(phone.now);
    tablet.observe(Observed::Ephemeral {
        conversation: chat_with(ALICE),
        on: true,
    });
    all(&phone, &mut tablet);
    assert!(facts_of(&tablet).is_empty());
}

#[test]
fn what_was_deleted_stays_deleted_on_both_sides() {
    let mut phone = Device::first();
    let gone = phone.gets(ALICE, member(ALICE), "1", "deleted here");
    phone.gets(ALICE, member(ALICE), "2", "deleted there");
    phone.gets(ALICE, member(ALICE), "3", "stays");
    phone.history.delete_for_me(&gone).unwrap();
    let mut tablet = new_device(phone.now);
    all(&phone, &mut tablet);
    assert_eq!(tablet.lines(ALICE), ["deleted there", "stays"]);

    let there = MessageRef::direct(member(ALICE), "2");
    tablet.history.delete_for_me(&there).unwrap();
    all(&phone, &mut tablet);
    assert_eq!(tablet.lines(ALICE), ["stays"]);

    tablet.now += 1;
    tablet.history.delete_all(tablet.now).unwrap();
    all(&phone, &mut tablet);
    assert!(tablet.lines(ALICE).is_empty());
}

#[test]
fn what_happens_during_the_handover_is_handed_over_too() {
    let mut phone = Device::first();
    phone.gets(ALICE, member(ALICE), "1", "helo");
    phone.gets(ALICE, member(ALICE), "2", "taken back");
    let since = phone.history.newest_row().unwrap();
    let mut tablet = new_device(phone.now);
    hand_over(&phone, &mut tablet, START_OVER, since);

    phone.gets_edit(ALICE, member(ALICE), "e", "1", "hello");
    phone.gets_deletion(ALICE, member(ALICE), "2");
    phone.gets(ALICE, member(ALICE), "3", "new");
    tablet.now = phone.now;
    hand_over(&phone, &mut tablet, Cursor::Since(since - 64), since);
    assert_eq!(tablet.lines(ALICE), ["hello", "new"]);
}

#[test]
fn a_message_that_takes_the_row_of_a_deleted_one_is_handed_over() {
    let mut phone = Device::first();
    let last = phone.gets(ALICE, member(ALICE), "1", "gone");
    let since = phone.history.newest_row().unwrap();
    phone
        .history
        .change(|merge| {
            let held = merge.rows.get(last.fact_id())?.unwrap();
            merge.rows.delete(&held.fact)
        })
        .unwrap();
    phone.gets(ALICE, member(ALICE), "2", "in its row");
    let mut tablet = new_device(phone.now);
    hand_over(&phone, &mut tablet, Cursor::Since(since - 64), since);
    assert_eq!(tablet.lines(ALICE), ["in its row"]);
}

fn edit(id: &str, text: &str) -> HistoryFact {
    HistoryFact::Edit(super::super::fact::EditFact {
        target: MessageRef::direct(member(ALICE), id),
        from: member(ALICE),
        edit_id: "forged".into(),
        recorded_at_ms: START,
        text: text.into(),
    })
}

fn deletion(id: &str) -> HistoryFact {
    HistoryFact::Deletion(super::super::fact::DeletionFact {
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

#[test]
fn a_bundle_under_another_key_or_not_a_bundle_changes_nothing() {
    let mut phone = Device::first();
    phone.gets(ALICE, member(ALICE), "1", "hello");
    let mut tablet = new_device(phone.now);
    let (used, other) = (key(), key());
    let bundle = phone
        .history
        .hand_over(&used, &phone.me(), START_OVER, 1)
        .unwrap();
    let from = phone.me();
    let taken = tablet
        .history
        .take_over(&bundle.bytes, &other, from, tablet.now);
    assert_eq!(taken.unwrap(), Some(0));
    let taken = tablet
        .history
        .take_over(b"\xff\xff", &used, from, tablet.now);
    assert_eq!(taken.unwrap(), None);
    assert!(facts_of(&tablet).is_empty());
}

#[test]
fn only_the_key_of_the_handover_opens_it() {
    let mut phone = Device::first();
    phone.gets(ALICE, member(ALICE), "1", "a very private text");
    phone.sync();
    let used = key();
    let bundle = phone
        .history
        .hand_over(&used, &phone.me(), START_OVER, 1)
        .unwrap();
    let holds = |needle: &[u8]| {
        bundle
            .bytes
            .windows(needle.len())
            .any(|window| window == needle)
    };
    assert!(!holds(b"private"));
    let id = MessageRef::direct(member(ALICE), "1").fact_id();
    assert!(holds(&EntryKeys::of(&used).name(id).0));
    for stored in phone.keys.all().unwrap() {
        assert!(!holds(&EntryKeys::of(&stored).name(id).0));
        assert!(!holds(&stored.to_secret_bytes()[25..]));
    }
    assert!(!holds(&FactId::deletion_of(id).0));
}

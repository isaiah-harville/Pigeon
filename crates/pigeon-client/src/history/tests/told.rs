// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! What another device told decides nothing about what this one gets live.

use pigeon_core::AccountName;

use super::super::fact::{ContactFact, HistoryFact, MessageFact, ReactionFact};
use super::super::rows::DAY_MS;
use super::handover::{all, new_device};
use super::takeover::lie;
use super::*;

/// Another device of Alice's.
const HER_TABLET: u8 = 0xa2;

fn alice() -> Conversation {
    let account = AccountName::new("directory.example", "alice").unwrap();
    Conversation::Direct(account.person_id())
}

fn told(conversation: Conversation, sender: u8, id: &str, at_ms: i64) -> HistoryFact {
    HistoryFact::Message(MessageFact {
        reference: MessageRef::direct(member(sender), id),
        conversation,
        mine: false,
        group_person: None,
        recorded_at_ms: at_ms,
        sent_at_ms: 0,
        content: text_content("told"),
    })
}

fn texts(device: &Device, conversation: &Conversation) -> Vec<String> {
    let messages = device.history.messages(conversation, None, 100).unwrap();
    messages.iter().map(line).collect()
}

fn delete(device: &mut Device, conversation: Conversation, from: u8, id: &str) {
    let by = device.author(member(from));
    device.observe(Observed::Deletion {
        conversation,
        by,
        message_id: id.into(),
    });
}

/// Alice reacts to message "1".
fn react(device: &mut Device, conversation: Conversation) {
    let by = device.author(member(ALICE));
    device.observe(Observed::Reaction {
        conversation,
        by,
        reaction_id: "r".into(),
        message_id: "1".into(),
        emoji: Some("+".into()),
    });
}

/// Alice edits message "1" to say "edited".
fn edit(device: &mut Device, conversation: Conversation) {
    let by = device.author(member(ALICE));
    device.observe(Observed::Edit {
        conversation,
        by,
        edit_id: "e".into(),
        message_id: "1".into(),
        text: "edited".into(),
    });
}

#[test]
fn a_reaction_goes_to_the_message_that_was_received() {
    let mut tablet = new_device(START);
    tablet.gets(ALICE, member(ALICE), "1", "real");
    let liar = Device::first();
    lie(
        &mut tablet,
        &liar,
        vec![told(chat_with(ALICE), BOB, "1", 0)],
    );
    react(&mut tablet, chat_with(ALICE));
    let shown = tablet.chat(ALICE).into_iter();
    let reactions: Vec<_> = shown
        .map(|message| (line(&message), message.reactions.len()))
        .collect();
    assert_eq!(reactions, [("told".into(), 0), ("real".into(), 1)]);
}

#[test]
fn a_deletion_reaches_the_real_message_past_one_that_was_told() {
    let mut tablet = new_device(START);
    let liar = Device::first();
    lie(
        &mut tablet,
        &liar,
        vec![told(alice(), HER_TABLET, "1", START)],
    );
    delete(&mut tablet, alice(), ALICE, "1");
    tablet.gets_content(alice(), member(ALICE), "1", text_content("real"));
    assert!(!texts(&tablet, &alice()).contains(&"real".to_string()));
}

#[test]
fn a_message_told_with_an_old_date_can_still_be_deleted_by_its_sender() {
    let mut phone = Device::first();
    phone.gets(ALICE, member(ALICE), "1", "real");
    phone.sync();
    let mut tablet = Device::beside(&phone, 2);
    let liar = Device::open(MemoryKeys::default(), MemoryStore::default(), 8);
    lie(
        &mut tablet,
        &liar,
        vec![told(chat_with(ALICE), ALICE, "1", 0)],
    );
    delete(&mut tablet, chat_with(ALICE), ALICE, "1");
    tablet.sync();
    assert_eq!(tablet.lines(ALICE), ["-"]);
}

#[test]
fn a_person_edits_and_deletes_a_told_message_from_another_device_of_theirs() {
    let mut tablet = new_device(START);
    let honest = Device::first();
    let old = || vec![told(alice(), HER_TABLET, "1", START - 1)];
    lie(&mut tablet, &honest, old());
    edit(&mut tablet, alice());
    assert_eq!(texts(&tablet, &alice()), ["edited"]);
    delete(&mut tablet, alice(), ALICE, "1");
    assert!(texts(&tablet, &alice()).is_empty());
    lie(&mut tablet, &honest, old());
    assert!(texts(&tablet, &alice()).is_empty(), "it does not come back");
}

#[test]
fn a_deletion_takes_no_chat_and_no_date_from_what_was_told() {
    let mut tablet = new_device(START);
    let liar = Device::first();
    lie(
        &mut tablet,
        &liar,
        vec![told(chat_with(BOB), ALICE, "1", 0)],
    );
    delete(&mut tablet, chat_with(ALICE), ALICE, "1");
    tablet.sync();
    tablet.gets(ALICE, member(ALICE), "1", "real");
    tablet.sync();
    let mut third = Device::beside(&tablet, 3);
    third.sync();
    for device in [&tablet, &third] {
        assert!(device.lines(BOB).is_empty());
        assert_eq!(device.lines(ALICE), ["-"]);
    }
}

#[test]
fn live_changes_to_a_told_message_stay_when_the_message_itself_arrives() {
    let mut tablet = new_device(START);
    let honest = Device::first();
    lie(
        &mut tablet,
        &honest,
        vec![told(alice(), HER_TABLET, "1", START)],
    );
    react(&mut tablet, alice());
    edit(&mut tablet, alice());
    tablet.gets_content(alice(), member(HER_TABLET), "1", text_content("real"));
    let shown = tablet.history.messages(&alice(), None, 10).unwrap();
    assert_eq!(
        (line(&shown[0]), shown[0].reactions.len()),
        ("edited".into(), 1)
    );
    tablet.sync();
    let third = {
        let mut third = Device::beside(&tablet, 3);
        third.sync();
        third
    };
    assert_eq!(texts(&third, &alice()), ["edited"]);
}

#[test]
fn live_changes_to_a_told_message_do_not_move_to_a_message_of_another_chat() {
    let mut tablet = new_device(START);
    let liar = Device::first();
    lie(&mut tablet, &liar, vec![told(alice(), BOB, "1", START)]);
    react(&mut tablet, alice());
    edit(&mut tablet, alice());
    tablet.gets(BOB, member(BOB), "1", "from Bob");
    let shown = tablet.chat(BOB).remove(0);
    assert_eq!(
        (line(&shown), shown.reactions.len()),
        ("from Bob".into(), 0)
    );
}

#[test]
fn a_change_to_a_told_message_reaches_the_store_only_as_its_senders_own() {
    let mut tablet = new_device(START);
    let liar = Device::first();
    lie(&mut tablet, &liar, vec![told(alice(), BOB, "1", START)]);
    delete(&mut tablet, alice(), ALICE, "1");
    tablet.sync();
    let mut third = Device::beside(&tablet, 3);
    third.gets(BOB, member(BOB), "1", "from Bob");
    third.sync();
    assert_eq!(third.lines(BOB), ["from Bob"]);
}

#[test]
fn a_told_read_mark_under_another_name_of_the_chat_moves_nothing() {
    let mut tablet = new_device(START);
    let me = tablet.me();
    let joined = ContactFact {
        person: PersonId::Device(member(ALICE)),
        writer: me,
        updated_at_ms: START,
        name: "Alice".into(),
        card: Vec::new(),
        blocked: false,
        vouched: Some(("directory.example".into(), "alice".into())),
        joined: true,
    };
    tablet
        .history
        .record_contacts(&me, vec![joined], START)
        .unwrap();
    tablet.gets_content(alice(), member(ALICE), "1", text_content("read"));
    let last = MessageRef::direct(member(ALICE), "1");
    tablet.history.mark_read([last]).unwrap();
    let read = tablet.history.read_up_to_ms(&alice()).unwrap();
    assert!(read.is_some());
    let mark = HistoryFact::ReadUpTo {
        conversation: chat_with(ALICE),
        at_ms: START * 2,
    };
    tablet.now += MINUTE;
    lie(&mut tablet, &Device::first(), vec![mark]);
    assert_eq!(tablet.history.read_up_to_ms(&alice()).unwrap(), read);
}

/// More would slow down every message that arrives later.
#[test]
fn a_device_keeps_a_bounded_number_of_told_contacts() {
    let liar = Device::first();
    let contacts = |range: std::ops::Range<u32>| -> Vec<_> {
        let contact = |n: u32| {
            let mut id = [0; 48];
            id[..4].copy_from_slice(&n.to_be_bytes());
            ContactFact {
                person: PersonId::Device(MemberId::from_bytes(&id).unwrap()),
                writer: liar.me(),
                updated_at_ms: START,
                name: "told".into(),
                card: Vec::new(),
                blocked: false,
                vouched: None,
                joined: false,
            }
        };
        range.map(contact).collect()
    };
    let mut tablet = new_device(START);
    for part in [0..6_000, 6_000..10_100] {
        let mut other = Device::open(MemoryKeys::default(), MemoryStore::default(), 1);
        let me = other.me();
        other
            .history
            .record_contacts(&me, contacts(part), START)
            .unwrap();
        all(&other, &mut tablet);
    }
    assert_eq!(tablet.history.contacts().unwrap().len(), 10_000);
}

#[test]
fn a_message_deleted_while_it_was_only_told_stays_deleted() {
    for is_same_chat in [true, false] {
        let mut tablet = new_device(START);
        let honest = Device::first();
        let chat = if is_same_chat {
            alice()
        } else {
            chat_with(BOB)
        };
        let message = told(alice(), HER_TABLET, "1", START);
        lie(&mut tablet, &honest, vec![message]);
        delete(&mut tablet, alice(), ALICE, "1");
        tablet.sync();
        tablet.history = History::open_at(&tablet.path, &[9; 32]).unwrap();
        tablet.gets_content(chat, member(HER_TABLET), "1", text_content("real"));
        tablet.sync();
        let mut third = Device::beside(&tablet, 3);
        third.sync();
        let expected = if is_same_chat { "-" } else { "real" };
        for device in [&tablet, &third] {
            assert_eq!(texts(device, &chat), [expected]);
        }
    }
}

#[test]
fn a_live_reaction_counts_though_the_device_that_told_of_the_message_made_it() {
    let reaction = || {
        HistoryFact::Reaction(ReactionFact {
            target: MessageRef::direct(member(HER_TABLET), "1"),
            from: member(ALICE),
            mine: false,
            reaction_id: "r".into(),
            recorded_at_ms: START,
            emoji: Some("-".into()),
        })
    };
    for teller in [1, ALICE] {
        let mut tablet = new_device(START);
        let teller = Device::open(MemoryKeys::default(), MemoryStore::default(), teller);
        let message = || told(alice(), HER_TABLET, "1", START);
        lie(&mut tablet, &teller, vec![message(), reaction()]);
        react(&mut tablet, alice());
        lie(&mut tablet, &teller, vec![reaction()]);
        tablet.gets_content(alice(), member(HER_TABLET), "1", text_content("real"));
        let shown = tablet.history.messages(&alice(), None, 10).unwrap();
        assert_eq!(shown[0].reactions.len(), 1);
        assert_eq!(shown[0].reactions[0].emoji, "+");
    }
}

/// A contact with a changed client can send a change at any time.
#[test]
fn a_late_change_to_a_told_message_is_refused_here_and_never_reaches_the_store() {
    for sender in [ALICE, HER_TABLET] {
        let mut phone = Device::first();
        phone.gets_content(alice(), member(sender), "1", text_content("old"));
        phone.now += 30 * DAY_MS;
        let mut tablet = new_device(phone.now);
        all(&phone, &mut tablet);
        edit(&mut tablet, alice());
        assert_eq!(texts(&tablet, &alice()), ["old"]);
        delete(&mut tablet, alice(), ALICE, "1");
        assert_eq!(texts(&tablet, &alice()), ["old"]);

        phone.sync();
        let mut beside = Device::beside(&phone, 2);
        beside.now = phone.now;
        all(&phone, &mut beside);
        edit(&mut beside, alice());
        delete(&mut beside, alice(), ALICE, "1");
        let mut devices = [phone, beside];
        settle(&mut devices);
        for device in &devices {
            assert_eq!(texts(device, &alice()), ["old"]);
        }
    }
}

#[test]
fn a_false_date_lets_no_late_change_reach_the_message_itself() {
    let mut phone = Device::first();
    phone.gets_content(alice(), member(ALICE), "1", text_content("old"));
    phone.sync();
    let mut tablet = Device::beside(&phone, 2);
    tablet.now = START + 30 * DAY_MS;
    let liar = Device::open(MemoryKeys::default(), MemoryStore::default(), 8);
    let recent = told(alice(), ALICE, "1", tablet.now);
    lie(&mut tablet, &liar, vec![recent]);
    edit(&mut tablet, alice());
    assert_eq!(texts(&tablet, &alice()), ["edited"]);
    tablet.sync();
    assert_eq!(texts(&tablet, &alice()), ["old"]);
}

#[test]
fn a_change_in_time_on_a_told_message_shows_and_stays() {
    let mut phone = Device::first();
    phone.gets_content(alice(), member(ALICE), "1", text_content("new"));
    phone.sync();
    let mut tablet = Device::beside(&phone, 2);
    tablet.now = phone.now;
    all(&phone, &mut tablet);
    edit(&mut tablet, alice());
    assert_eq!(texts(&tablet, &alice()), ["edited"]);
    tablet.sync();
    let mut devices = [phone, tablet];
    settle(&mut devices);
    for device in &devices {
        assert_eq!(texts(device, &alice()), ["edited"]);
    }
}

#[test]
fn deleting_all_history_forgets_changes_that_wait() {
    let mut tablet = new_device(START);
    let honest = Device::first();
    lie(&mut tablet, &honest, vec![told(alice(), ALICE, "1", START)]);
    edit(&mut tablet, alice());
    let waiting = |device: &Device| -> i64 {
        let count = "SELECT count(*) FROM pending";
        device
            .history
            .db
            .query_row(count, [], |row| row.get(0))
            .unwrap()
    };
    assert_eq!(waiting(&tablet), 1);
    let now = tablet.now;
    tablet.history.delete_all(now).unwrap();
    assert_eq!(waiting(&tablet), 0);
}

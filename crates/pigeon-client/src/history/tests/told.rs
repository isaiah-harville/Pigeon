// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! What another device told decides nothing about what this one gets live.

use pigeon_core::AccountName;

use super::super::fact::{ContactFact, HistoryFact, MessageFact};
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
    let by = tablet.author(member(ALICE));
    tablet.observe(Observed::Reaction {
        conversation: chat_with(ALICE),
        by,
        reaction_id: "r".into(),
        message_id: "1".into(),
        emoji: Some("+".into()),
    });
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
    let old = told(alice(), HER_TABLET, "1", START - 1);
    lie(&mut tablet, &honest, vec![old]);
    let by = tablet.author(member(ALICE));
    tablet.observe(Observed::Edit {
        conversation: alice(),
        by,
        edit_id: "e".into(),
        message_id: "1".into(),
        text: "edited".into(),
    });
    assert_eq!(texts(&tablet, &alice()), ["edited"]);
    delete(&mut tablet, alice(), ALICE, "1");
    assert!(texts(&tablet, &alice()).is_empty());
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

// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! A chat with a device that turns out to be one of a person's.

use pigeon_core::AccountName;

use super::*;
use crate::history::ContactFact;

const WATCH: u8 = 0xa5;

fn alice() -> Conversation {
    Conversation::Direct(AccountName::new("Example", "alice").unwrap().person_id())
}

fn joins(phone: &mut Device, device: u8) {
    let contact = ContactFact {
        person: PersonId::Device(member(device)),
        writer: phone.me(),
        updated_at_ms: 0,
        name: "Alice".into(),
        card: Vec::new(),
        blocked: false,
        vouched: Some(("Example".into(), "alice".into())),
        joined: true,
    };
    let now = phone.now;
    let me = phone.me();
    phone
        .history
        .record_contacts(&me, vec![contact], now)
        .unwrap();
}

fn shown(phone: &Device, chat: &Conversation) -> Vec<String> {
    let messages = phone.history.messages(chat, None, 10).unwrap();
    messages.iter().map(line).collect()
}

#[test]
fn chats_with_two_devices_of_a_person_become_one_on_every_device() {
    let mut phone = Device::first();
    phone.gets(ALICE, member(ALICE), "1", "from the phone");
    phone.gets(WATCH, member(WATCH), "2", "from the watch");
    phone.gets(BOB, member(BOB), "3", "someone else");
    assert_eq!(phone.history.conversations().unwrap().len(), 3);
    let read = MessageRef::direct(member(WATCH), "2");
    phone.history.mark_read([read]).unwrap();

    joins(&mut phone, ALICE);
    joins(&mut phone, WATCH);
    phone.gets_content(alice(), member(WATCH), "4", text_content("from the person"));
    phone.sync();
    let mut tablet = Device::beside(&phone, 2);
    tablet.sync();
    for device in [&phone, &tablet] {
        let history = &device.history;
        let lines = ["from the phone", "from the watch", "from the person"];
        assert_eq!(shown(device, &alice()), lines);
        assert_eq!(shown(device, &chat_with(ALICE)), lines, "by the old name");
        assert_eq!(history.conversations().unwrap(), [alice(), chat_with(BOB)]);
        assert!(history.read_up_to_ms(&alice()).unwrap().is_some());
        let found = history.search("from", Some(&alice()), None, 10).unwrap();
        assert_eq!(found.messages.len(), 3);
        assert!(
            found
                .messages
                .iter()
                .all(|found| found.conversation == alice())
        );
        assert_eq!(history.contacts().unwrap().len(), 1);
    }
    phone.history.clear(&alice()).unwrap();
    assert_eq!(phone.history.conversations().unwrap(), [chat_with(BOB)]);
}

#[test]
fn any_device_of_a_person_may_change_what_another_sent_and_nobody_else_may() {
    let mut phone = Device::first();
    phone.gets(ALICE, member(ALICE), "1", "tpyo");
    let edit = |phone: &mut Device, from, id: &str, text: &str| {
        let by = phone.author(from);
        phone.observe(Observed::Edit {
            conversation: alice(),
            by,
            edit_id: id.into(),
            message_id: "1".into(),
            text: text.into(),
        });
    };
    edit(&mut phone, member(WATCH), "e0", "too early");
    assert_eq!(
        phone.lines(ALICE),
        ["tpyo"],
        "nothing says the watch is hers"
    );

    joins(&mut phone, ALICE);
    edit(&mut phone, member(WATCH), "e1", "typo");
    let me = phone.me();
    edit(&mut phone, me, "e2", "not mine to change");
    phone.gets_edit(BOB, member(BOB), "e3", "1", "from another chat");
    assert_eq!(shown(&phone, &alice()), ["typo"]);
}

#[test]
fn a_chat_stays_ephemeral_when_its_device_joins_a_person() {
    let mut phone = Device::first();
    phone.observe(Observed::Ephemeral {
        conversation: chat_with(ALICE),
        on: true,
    });
    joins(&mut phone, ALICE);
    assert!(phone.history.is_ephemeral(&alice()).unwrap());
    phone.gets_content(alice(), member(ALICE), "1", text_content("not kept"));
    assert!(shown(&phone, &alice()).is_empty());
    phone.observe(Observed::Ephemeral {
        conversation: alice(),
        on: false,
    });
    phone.gets_content(alice(), member(ALICE), "2", text_content("kept"));
    assert_eq!(shown(&phone, &alice()), ["kept"]);
}

#[test]
fn a_person_shows_one_reaction_whichever_device_they_react_from() {
    let mut phone = Device::first();
    joins(&mut phone, ALICE);
    joins(&mut phone, WATCH);
    phone.gets_content(alice(), member(ALICE), "1", text_content("lunch?"));
    let mut react = |from: MemberId, id: &str, emoji: Option<&str>| {
        let by = phone.author(from);
        phone.observe(Observed::Reaction {
            conversation: alice(),
            by,
            reaction_id: id.into(),
            message_id: "1".into(),
            emoji: emoji.map(Into::into),
        });
        let messages = phone.history.messages(&alice(), None, 1).unwrap();
        let shown = messages[0].reactions.iter();
        shown
            .map(|reaction| (reaction.mine, reaction.emoji.clone()))
            .collect::<Vec<_>>()
    };
    let me = member(1);
    react(member(ALICE), "r1", Some("yes"));
    assert_eq!(
        react(member(WATCH), "r2", Some("no")),
        [(false, "no".into())]
    );
    assert_eq!(
        react(me, "r3", Some("ok")),
        [(false, "no".into()), (true, "ok".into())]
    );
    assert_eq!(react(member(ALICE), "r4", None), [(true, "ok".into())]);
}

#[test]
fn a_lifted_block_is_lifted_for_a_device_that_has_only_the_history() {
    let mut phone = Device::first();
    let me = phone.me();
    let Conversation::Direct(person) = alice() else {
        panic!("a chat with a person");
    };
    let blocked = ContactFact {
        person,
        writer: me,
        updated_at_ms: 0,
        name: "Alice".into(),
        card: Vec::new(),
        blocked: true,
        vouched: None,
        joined: false,
    };
    for (contacts, is_blocked) in [(vec![blocked], true), (Vec::new(), false)] {
        let now = phone.now;
        phone.history.record_contacts(&me, contacts, now).unwrap();
        phone.sync();
        let mut tablet = Device::beside(&phone, 2);
        tablet.sync();
        assert_eq!(tablet.history.contacts().unwrap()[0].blocked, is_blocked);
    }
}

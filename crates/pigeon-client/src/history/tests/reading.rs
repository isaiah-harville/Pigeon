// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Paging and search.

use super::super::rows::DAY_MS;
use super::*;

#[test]
fn pages_cover_a_chat_once_from_the_newest_back() {
    let mut phone = Device::first();
    for id in 0..95 {
        if id % 10 == 0 {
            phone.now += DAY_MS;
        }
        phone.gets(ALICE, member(ALICE), &id.to_string(), &id.to_string());
    }
    let (mut seen, mut before) = (Vec::new(), None);
    loop {
        let page = phone
            .history
            .messages(&chat_with(ALICE), before, 20)
            .unwrap();
        let Some(oldest) = page.first() else { break };
        before = Some(oldest.position());
        assert!(page.len() == 20 || oldest.message.id() == "0");
        seen.splice(0..0, page.iter().map(line));
    }
    let all: Vec<_> = (0..95).map(|id| id.to_string()).collect();
    assert_eq!(seen, all);
}

#[test]
fn a_chat_keeps_its_order_when_the_clock_steps_back() {
    let mut phone = Device::first();
    for id in ["1", "2", "3"] {
        phone.gets(ALICE, member(ALICE), id, id);
        phone.now -= MINUTE;
    }
    assert_eq!(phone.lines(ALICE), ["1", "2", "3"]);
}

#[test]
fn chats_are_listed_by_their_newest_message() {
    let mut phone = Device::first();
    phone.gets(ALICE, member(ALICE), "1", "a");
    phone.gets(BOB, member(BOB), "1", "b");
    let list = |phone: &Device| phone.history.conversations().unwrap();
    assert_eq!(list(&phone), [chat_with(BOB), chat_with(ALICE)]);
    phone.gets(ALICE, member(ALICE), "2", "a again");
    assert_eq!(list(&phone), [chat_with(ALICE), chat_with(BOB)]);
}

#[test]
fn search_finds_current_text_and_file_names_and_nothing_deleted() {
    let mut phone = Device::first();
    phone.gets(ALICE, member(ALICE), "1", "Dinner at Älva");
    phone.gets(ALICE, member(ALICE), "2", "dinner is off");
    phone.gets(BOB, member(BOB), "1", "lunch");
    phone.gets_edit(BOB, member(BOB), "e", "1", "DINNER instead");
    phone.gets(ALICE, member(ALICE), "3", "dinner, deleted");
    phone.gets_deletion(ALICE, member(ALICE), "3");
    let Content::Text { .. } = text_content("") else {
        unreachable!()
    };
    let photo = Content::Text {
        text: String::new(),
        reply: None,
        link_preview: None,
        preview_image: None,
        attachments: vec![relay_attachment("dinner-menu.jpg", b"jpeg")],
    };
    phone.gets_content(chat_with(BOB), member(BOB), "2", photo);

    let find = |query: &str, chat: Option<u8>| -> Vec<String> {
        let chat = chat.map(chat_with);
        let page = phone
            .history
            .search(query, chat.as_ref(), None, 10)
            .unwrap();
        assert!(page.next.is_none());
        page.messages.iter().map(line).collect()
    };
    let everywhere = ["", "DINNER instead", "dinner is off", "Dinner at Älva"];
    assert_eq!(find("dinner", None), everywhere);
    assert_eq!(find("DINNER", Some(ALICE)), everywhere[2..]);
    assert_eq!(find("älva", None), ["Dinner at Älva"]);
    assert!(find("lunch", None).is_empty(), "it was edited away");
    assert!(find("  ", None).is_empty());

    let mut found = Vec::new();
    let mut before = None;
    loop {
        let page = phone.history.search("dinner", None, before, 1).unwrap();
        found.extend(page.messages.iter().map(line));
        before = page.next;
        if before.is_none() {
            break;
        }
    }
    assert_eq!(found, everywhere, "one at a time gives the same");
}

#[test]
fn contacts_and_group_names_come_back_without_a_higher_trust() {
    let mut phone = Device::first();
    let contact = |name: &str, blocked| ContactFact {
        person: PersonId::Device(member(ALICE)),
        writer: member(1),
        updated_at_ms: 0,
        name: name.into(),
        card: vec![4, 5, 6],
        blocked,
        vouched: Some(("Example".into(), "alice".into())),
        joined: false,
    };
    let write = |phone: &mut Device, contact| {
        let now = phone.now;
        phone
            .history
            .record_contacts(&member(1), vec![contact], now)
            .unwrap();
    };
    write(&mut phone, contact("Al", false));
    phone.sync();
    let entries = phone.store.entries();
    write(&mut phone, contact("Al", false));
    phone.sync();
    assert_eq!(phone.store.entries(), entries, "nothing changed");
    write(&mut phone, contact("Alice", true));
    phone.observe(Observed::GroupName {
        group: [7; 32],
        name: "Book club".into(),
    });
    phone.sync();
    let mut tablet = Device::beside(&phone, 2);
    tablet.sync();
    let contacts = tablet.history.contacts().unwrap();
    assert_eq!(contacts.len(), 1);
    assert!(contacts[0].name == "Alice" && contacts[0].blocked);
    let name = tablet.history.group_name(&[7; 32]).unwrap();
    assert_eq!(name.as_deref(), Some("Book club"));
}

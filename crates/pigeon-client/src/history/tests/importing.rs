// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Taking over what a host kept itself.

use super::*;

const GROUP: [u8; 32] = [7; 32];

fn text(text: &str, earlier: &[&str]) -> HistoryBody {
    HistoryBody::Text {
        text: text.into(),
        earlier: earlier.iter().map(|text| (*text).into()).collect(),
        reply: Some(Reply {
            message_id: String::new(),
            quote: "quoted".into(),
        }),
        link_preview: None,
        preview_image: None,
        attachments: vec![relay_attachment("cat.jpg", b"cat")],
    }
}

fn imported(from: u8, id: &str, at_ms: i64, body: HistoryBody) -> ImportedMessage {
    ImportedMessage {
        message: MessageRef::direct(member(from), id),
        conversation: chat_with(ALICE),
        mine: from == 1,
        recorded_at_ms: at_ms,
        sent_at_ms: at_ms - 5,
        body,
        reactions: Vec::new(),
    }
}

fn shown(message: &ImportedMessage) -> HistoryMessage {
    HistoryMessage {
        message: message.message.clone(),
        conversation: message.conversation,
        mine: message.mine,
        recorded_at_ms: message.recorded_at_ms,
        sent_at_ms: match message.body {
            HistoryBody::Deleted => 0,
            _ => message.sent_at_ms,
        },
        body: message.body.clone(),
        reactions: message.reactions.clone(),
        origin: HistoryOrigin::ThisDevice,
    }
}

fn everything() -> HistoryImport {
    let mut edited = imported(ALICE, "2", START + 2, text("third", &["first", "second"]));
    edited.reactions = vec![
        Reaction {
            from: member(ALICE),
            mine: false,
            emoji: "a".into(),
        },
        Reaction {
            from: member(1),
            mine: true,
            emoji: "b".into(),
        },
    ];
    HistoryImport {
        messages: vec![
            imported(1, "1", START, text("mine", &[])),
            edited,
            imported(ALICE, "3", START + 3, HistoryBody::Deleted),
            imported(1, "4", START + 4, HistoryBody::Screenshot),
            imported(
                ALICE,
                "5",
                START + 5,
                HistoryBody::RelaysShared(vec!["wss://relay.example/ws".into()]),
            ),
        ],
        removed: vec![MessageRef::group(GROUP, member(ALICE), "gone")],
        ephemeral: vec![chat_with(BOB)],
        notes: vec![HistoryNote {
            conversation: chat_with(ALICE),
            id: "1".into(),
            bytes: b"sent".to_vec(),
        }],
    }
}

#[test]
fn what_is_imported_reads_back_the_same_however_often_it_is_done() {
    let mut phone = Device::first();
    let import = everything();
    for _ in 0..2 {
        phone
            .history
            .import_messages(&import, START + MINUTE)
            .unwrap();
        phone.restart();
        let expected: Vec<_> = import.messages.iter().map(shown).collect();
        assert!(phone.chat(ALICE) == expected);
        assert_eq!(phone.history.notes().unwrap(), import.notes);
        assert!(phone.history.is_ephemeral(&chat_with(BOB)).unwrap());
    }
}

#[test]
fn an_import_that_fails_part_way_leaves_nothing() {
    let mut phone = Device::first();
    phone
        .history
        .db
        .execute_batch(
            "CREATE TEMP TRIGGER full BEFORE INSERT ON notes
             BEGIN SELECT RAISE(ABORT, 'disk full'); END;",
        )
        .unwrap();
    assert!(
        phone
            .history
            .import_messages(&everything(), START + MINUTE)
            .is_err()
    );
    phone.restart();
    assert!(phone.chat(ALICE).is_empty());
    assert!(!phone.history.is_ephemeral(&chat_with(BOB)).unwrap());
    phone
        .history
        .import_messages(&everything(), START + MINUTE)
        .unwrap();
    assert_eq!(phone.chat(ALICE).len(), 5);
}

#[test]
fn a_late_copy_of_an_imported_deletion_stays_away() {
    let mut phone = Device::first();
    phone
        .history
        .import_messages(&everything(), START + MINUTE)
        .unwrap();
    phone.gets_content(
        Conversation::Group(GROUP),
        member(ALICE),
        "gone",
        text_content("back"),
    );
    assert!(
        phone
            .history
            .messages(&Conversation::Group(GROUP), None, 10)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn an_imported_message_changes_like_any_other() {
    let mut phone = Device::first();
    phone
        .history
        .import_messages(&everything(), START + MINUTE)
        .unwrap();
    phone.gets_edit(ALICE, member(ALICE), "e", "2", "fourth");
    phone.gets_deletion(ALICE, member(1), "1");
    assert_eq!(
        phone.lines(ALICE),
        ["-", "fourth", "-", "screenshot", "relays"]
    );
}

#[test]
fn a_reaction_replaces_an_imported_one_on_a_message_from_a_clock_that_ran_ahead() {
    let mut phone = Device::first();
    let mut import = everything();
    import.messages[1].recorded_at_ms = START + 1_000_000_000;
    phone.history.import_messages(&import, phone.now).unwrap();
    phone.observe(Observed::Reaction {
        conversation: chat_with(ALICE),
        by: phone.author(member(ALICE)),
        reaction_id: "r".into(),
        message_id: "2".into(),
        emoji: None,
    });
    let message = phone.chat(ALICE).pop().unwrap();
    let emoji: Vec<_> = message.reactions.iter().map(|r| r.emoji.as_str()).collect();
    assert_eq!(emoji, ["b"]);
}

#[test]
fn an_imported_message_from_after_everything_was_deleted_stays_with_its_reaction() {
    let mut phone = Device::first();
    phone.gets(ALICE, member(ALICE), "1", "old");
    phone.history.delete_all(phone.now).unwrap();
    phone.sync();
    let mut other = Device::beside(&phone, 2);
    let mut import = everything();
    import.messages = vec![import.messages.remove(1)];
    import.messages[0].recorded_at_ms = phone.now + MINUTE;
    other
        .history
        .import_messages(&import, phone.now + 2 * MINUTE)
        .unwrap();
    other.sync();
    assert_eq!(other.lines(ALICE), ["third"]);
    assert_eq!(other.chat(ALICE)[0].reactions.len(), 2);
}

#[test]
fn a_message_too_large_for_an_entry_is_left_out_alone() {
    let mut phone = Device::first();
    let mut import = everything();
    import.messages[0].body = text(&"x".repeat(300 * 1024), &[]);
    phone
        .history
        .import_messages(&import, START + MINUTE)
        .unwrap();
    assert_eq!(phone.chat(ALICE).len(), 4);
}

#[test]
fn the_host_sets_which_chats_are_ephemeral() {
    let mut phone = Device::first();
    phone.history.set_ephemeral(&[chat_with(ALICE)]).unwrap();
    phone.gets(ALICE, member(ALICE), "1", "not written");
    phone.history.set_ephemeral(&[]).unwrap();
    phone.gets(ALICE, member(ALICE), "2", "written");
    assert_eq!(phone.lines(ALICE), ["written"]);
}

#[test]
fn an_edit_in_an_ephemeral_chat_is_noted_only_for_a_message_history_holds() {
    let mut phone = Device::first();
    phone.gets(ALICE, member(1), "kept", "kept");
    phone.history.set_ephemeral(&[chat_with(ALICE)]).unwrap();
    let edit = |id: &str| Observed::Edit {
        conversation: chat_with(ALICE),
        by: phone.author(member(1)),
        edit_id: "e".into(),
        message_id: id.into(),
        text: "edited".into(),
    };
    assert!(phone.history.notes_send_of(&edit("kept")).unwrap());
    assert!(!phone.history.notes_send_of(&edit("vanishes")).unwrap());
}

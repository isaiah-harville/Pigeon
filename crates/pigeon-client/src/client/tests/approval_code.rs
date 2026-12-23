// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! How two devices come to show one code, and that an approval needs it.

use proto::history_note::Body as Note;

use super::approval::{Home, PHONE, TABLET, asked, overhear};
use super::*;

pub(super) fn tell(home: &mut Home, from: usize, to: usize, note: Note) {
    let to = home.id(to);
    let command = ClientCommand::tell_device_of_history(new_uuid(), new_uuid(), to, note, vec![]);
    home.devices.at(from).execute(command.unwrap()).unwrap();
}

fn hello(byte: u8) -> Note {
    Note::Hello(proto::HistoryHello {
        name: "Tablet".into(),
        model: "Tablet".into(),
        commitment: vec![byte; 32],
    })
}

#[test]
fn before_an_approval_the_older_device_sends_nothing_but_random_bytes() {
    let mut home = Home::new();
    home.open();
    home.list(&[PHONE, TABLET]);
    let tablet = home.devices.at(TABLET);
    tablet.ask_for_old_messages("Tablet", "Tablet").unwrap();
    let mut heard = Vec::new();
    for _ in 0..6 {
        overhear(&mut home, TABLET, PHONE);
        heard.extend(overhear(&mut home, PHONE, TABLET));
        home.carry(PHONE);
    }
    assert!(home.code_on(TABLET, PHONE).is_some());
    let [proto::history_note::Body::Challenge(nonce)] = heard.as_slice() else {
        panic!("only one challenge leaves before the approval, not {heard:?}");
    };
    assert_eq!(nonce.len(), 32);
}

#[test]
fn an_approval_needs_the_code_that_the_user_saw() {
    let mut home = asked();
    let id = home.id(TABLET);
    let refused = home
        .devices
        .at(PHONE)
        .approve_history(&id, "1000 1000 1000");
    assert!(matches!(refused, Err(ClientError::NotAllowed(_))));
    let refused = home.devices.at(PHONE).approve_history(&id, "");
    assert!(matches!(refused, Err(ClientError::NotAllowed(_))));
    home.sync();
    assert!(home.chat(TABLET).is_empty());
}

#[test]
fn a_device_without_a_code_cannot_be_approved() {
    let mut home = Home::new();
    home.open();
    home.list(&[PHONE, TABLET]);
    home.say(PHONE, "the two devices have a chat");
    let tablet = home.devices.at(TABLET);
    tablet.ask_for_old_messages("Tablet", "Tablet").unwrap();
    home.devices.unreachable.insert(TABLET);
    home.devices.settle();
    let prompt = home.prompts(PHONE).remove(0);
    assert_eq!(prompt.code, None);
    assert!(home.news(PHONE).is_empty(), "nothing to ask the user yet");
    let refused = home.devices.at(PHONE).approve_history(&prompt.device, "");
    assert!(matches!(refused, Err(ClientError::NotAllowed(_))));
}

#[test]
fn an_approval_needs_a_fresh_list() {
    let mut home = asked();
    let id = home.id(TABLET);
    let code = home.code_on(TABLET, PHONE).unwrap();
    let list = home
        .devices
        .list_of("alice", 2, |device| home.added[&device], |_| true);
    let phone = home.devices.at(PHONE);
    let long_ago = now_ms() - 11 * 60 * 1000;
    phone
        .execute(ClientCommand::apply_device_list("old", list.clone(), None, long_ago).unwrap())
        .unwrap();
    let refused = phone.approve_history(&id, &code);
    assert!(matches!(refused, Err(ClientError::DeviceListTooOld)));
    phone.apply_device_list(&list).unwrap();
    phone.approve_history(&id, &code).unwrap();
}

#[test]
fn a_nonce_that_was_not_committed_to_makes_no_code() {
    let mut home = asked();
    tell(&mut home, TABLET, PHONE, hello(1));
    tell(&mut home, TABLET, PHONE, Note::Reveal(vec![2; 32]));
    overhear(&mut home, TABLET, PHONE);
    let prompt = home.prompts(PHONE).remove(0);
    assert_eq!(prompt.code, None);
}

#[test]
fn another_commitment_ends_an_approval() {
    let mut home = asked();
    home.approve(PHONE, TABLET);
    tell(&mut home, TABLET, PHONE, hello(1));
    home.devices.settle();
    home.sync();
    assert!(home.chat(TABLET).is_empty());
    assert_eq!(home.prompts(PHONE).len(), 1);
}

/// Otherwise an older device could try challenges until the code is the one it
/// wants, once it knows the nonce.
#[test]
fn a_nonce_is_opened_for_one_challenge_only() {
    let mut home = asked();
    let before = home.code_on(TABLET, PHONE);
    tell(&mut home, PHONE, TABLET, Note::Challenge(vec![1; 32]));
    overhear(&mut home, PHONE, TABLET);
    assert!(before.is_some());
    assert_eq!(home.code_on(TABLET, PHONE), None);
    let said = overhear(&mut home, TABLET, PHONE);
    assert!(
        matches!(said.as_slice(), [Note::Hello(_)]),
        "a new commitment, and nothing opened: {said:?}"
    );
}

#[test]
fn a_device_gets_few_challenges_a_day() {
    let mut home = asked();
    let mut answered = 0;
    for byte in 0..20 {
        tell(&mut home, TABLET, PHONE, hello(byte));
        overhear(&mut home, TABLET, PHONE);
        answered += overhear(&mut home, PHONE, TABLET).len();
    }
    assert_eq!(answered, 4, "and the one it asked with");
}

#[test]
fn a_device_starts_over_for_few_challenges_a_day() {
    let mut home = asked();
    let mut hellos = 0;
    for byte in 0..20 {
        tell(&mut home, PHONE, TABLET, Note::Challenge(vec![byte; 32]));
        overhear(&mut home, PHONE, TABLET);
        let said = overhear(&mut home, TABLET, PHONE);
        let hello = |note: &&Note| matches!(note, Note::Hello(_));
        hellos += said.iter().filter(hello).count();
        overhear(&mut home, PHONE, TABLET);
    }
    assert_eq!(hellos, 5);
}

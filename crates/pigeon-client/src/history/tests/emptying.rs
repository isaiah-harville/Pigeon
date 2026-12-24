// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Emptying the shared store leaves every device's own history alone.

use super::recovery::{backed_up, new_device, phase, refusal, restore, turn_on};
use super::*;

fn empty(device: &mut Device) -> Result<(), HistoryError> {
    let now = device.now;
    device.syncer().empty_store(now)
}

#[test]
fn an_emptied_store_holds_nothing_and_each_device_keeps_its_history() {
    let mut phone = Device::first();
    let photo = relay_attachment("a.jpg", b"photo");
    let content = Content::Text {
        text: "look".into(),
        reply: None,
        link_preview: None,
        preview_image: None,
        attachments: vec![photo],
    };
    phone.gets_content(chat_with(ALICE), member(ALICE), "1", content);
    let message = MessageRef::direct(member(ALICE), "1");
    phone
        .history
        .keep_attachment(&message, 0, &mut &b"photo"[..])
        .unwrap();
    phone.sync();
    let mut tablet = Device::beside(&phone, 2);
    tablet.sync();

    empty(&mut phone).unwrap();
    assert!(phone.store.entries().is_empty() && phone.store.media_ids().is_empty());
    let mut kept = Vec::new();
    phone
        .history
        .open_attachment(&message, 0, &mut kept)
        .unwrap();
    assert_eq!(kept, b"photo");

    tablet.sync();
    assert!(tablet.store.entries().is_empty(), "nothing is sent again");
    tablet.gets(ALICE, member(ALICE), "2", "later");
    tablet.sync();
    assert_eq!(tablet.store.entries().len(), 1);
    assert_eq!(phone.lines(ALICE), ["look"]);
    assert_eq!(tablet.lines(ALICE), ["look", "later"]);
}

#[test]
fn a_store_that_is_used_again_gets_everything_again() {
    let mut phone = Device::first();
    phone.gets(ALICE, member(ALICE), "1", "old");
    let gone = phone.gets(ALICE, member(ALICE), "2", "deleted");
    phone.sync();
    phone.history.delete_for_me(&gone).unwrap();
    empty(&mut phone).unwrap();
    phone.sync();
    let mut tablet = Device::beside(&phone, 2);
    tablet.sync();
    assert_eq!(tablet.lines(ALICE), ["old"]);
}

#[test]
fn an_emptied_store_closes_the_recovery_key_on_every_device() {
    let (mut phone, key) = backed_up(true);
    let mut tablet = Device::beside(&phone, 2);
    tablet.sync();
    empty(&mut phone).unwrap();
    assert_eq!(phone.store.copies().len(), 1, "only the notice is left");
    assert_eq!(phase(&phone), RecoveryPhase::Off);
    tablet.keys.arrive();
    tablet.sync();
    assert!(tablet.store.entries().is_empty());
    let mut next = new_device(&phone.store, true, 3);
    assert!(matches!(
        refusal(restore(&mut next, &key)),
        RecoveryError::TurnedOff { .. }
    ));

    let new = turn_on(&mut phone);
    phone.sync();
    restore(&mut next, &new).unwrap();
    assert_eq!(next.lines(ALICE), ["before"]);
}

#[test]
fn emptying_can_stop_at_every_call_and_be_done_again() {
    for has_recovery_key in [false, true] {
        let (mut phone, _) = backed_up(true);
        if !has_recovery_key {
            phone = Device::first();
            phone.gets(ALICE, member(ALICE), "1", "before");
            phone.sync();
        }
        for calls in 0.. {
            assert!(calls < 50, "it never ends");
            *phone.store.fail_after.lock().unwrap() = Some(calls);
            let done = empty(&mut phone);
            *phone.store.fail_after.lock().unwrap() = None;
            phone.restart();
            assert_eq!(phone.lines(ALICE), ["before"]);
            if done.is_ok() {
                break;
            }
            let mut other = new_device(&phone.store.copy_of(), true, 9);
            other.keys = phone.keys.clone();
            if calls % 2 == 1 {
                phone.sync();
                other.store = phone.store.copy_of();
                other.sync();
                assert_eq!(other.lines(ALICE), ["before"], "a user who went on syncing");
            }
        }
        assert!(phone.store.entries().is_empty());
        assert_eq!(phone.store.copies().len(), usize::from(has_recovery_key));
    }
}

#[test]
fn emptying_leaves_the_store_of_another_account_alone() {
    let mut phone = Device::first();
    phone.gets(ALICE, member(ALICE), "1", "theirs");
    phone.sync();
    *phone.store.owner.lock().unwrap() = 7;
    assert!(matches!(empty(&mut phone), Err(HistoryError::OtherOwner)));
    assert_eq!(phone.store.entries().len(), 1);
}

#[test]
fn emptying_a_store_that_the_person_erased_succeeds() {
    let mut phone = Device::first();
    phone.gets(ALICE, member(ALICE), "1", "old");
    phone.sync();
    phone.store.replace(Vec::new());
    *phone.store.erased.lock().unwrap() = true;
    empty(&mut phone).unwrap();
    assert!(phone.store.entries().is_empty());
    assert_eq!(phone.lines(ALICE), ["old"]);
}

#[test]
fn an_edit_of_a_message_from_an_ephemeral_chat_never_reaches_the_store() {
    let mut phone = Device::first();
    let toggle = |on| Observed::Ephemeral {
        conversation: chat_with(ALICE),
        on,
    };
    phone.observe(toggle(true));
    phone.gets(ALICE, member(ALICE), "1", "vanishes");
    let me = phone.me();
    phone.gets(ALICE, me, "2", "mine vanishes");
    phone.observe(toggle(false));
    phone.gets_edit(ALICE, member(ALICE), "e1", "1", "vanishes, edited");
    phone.gets_edit(ALICE, me, "e2", "2", "mine vanishes, edited");
    phone.gets_deletion(ALICE, member(ALICE), "1");
    phone.sync();
    assert!(phone.store.entries().is_empty());

    phone.gets(ALICE, member(ALICE), "3", "kept");
    phone.sync();
    phone.syncer().restart().unwrap();
    phone.sync();
    empty(&mut phone).unwrap();
    phone.sync();
    assert_eq!(phone.store.entries().len(), 1, "only the kept message");
    let mut tablet = Device::beside(&phone, 2);
    tablet.sync();
    assert_eq!(tablet.lines(ALICE), ["kept"]);
}

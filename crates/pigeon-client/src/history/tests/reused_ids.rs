// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! One id for two messages, or two edits, of a contact.

use super::super::fact::{EditFact, FactId, HistoryFact, MessageFact};
use super::super::key::EntryKeys;
use super::super::late::{set_apart, set_edit_apart};
use super::super::rows::DAY_MS;
use super::late::{phone_and_tablet, send_again};
use super::takeover::lie;
use super::told::{alice, delete, texts, told};
use super::*;

fn id() -> MessageRef {
    MessageRef::direct(member(ALICE), "1")
}

#[test]
fn what_the_user_deletes_stays_deleted_where_it_has_another_id() {
    for is_clear in [false, true] {
        let mut devices = phone_and_tablet();
        send_again(&mut devices[1], "new words");
        settle(&mut devices);
        assert_eq!(texts(&devices[0], &alice()), ["old", "new words"]);

        let mut third = Device::beside(&devices[0], 3);
        third.now = devices[0].now;
        send_again(&mut third, "new words");
        if is_clear {
            third.history.clear(&alice()).unwrap();
        } else {
            third.history.delete_for_me(&id()).unwrap();
        }
        let [phone, tablet] = devices;
        let mut devices = [phone, tablet, third];
        settle(&mut devices);
        for device in &devices {
            let shown = texts(device, &alice());
            assert!(!shown.contains(&"new words".into()), "{shown:?}");
        }
    }
}

#[test]
fn words_that_the_user_deleted_do_not_come_back_with_an_earlier_copy() {
    let mut phone = Device::first();
    send_again(&mut phone, "unwanted");
    let mut tablet = Device::beside(&phone, 2);
    tablet.now += 30 * DAY_MS;
    send_again(&mut tablet, "wanted");
    tablet.now += DAY_MS;
    send_again(&mut tablet, "unwanted");
    let shown = tablet.history.messages(&alice(), None, 9).unwrap();
    tablet.history.delete_for_me(&shown[1].message).unwrap();
    let mut devices = [phone, tablet];
    settle(&mut devices);
    for device in &devices {
        assert_eq!(texts(device, &alice()), ["wanted"]);
    }
}

#[test]
fn deleting_the_old_message_leaves_the_new_words() {
    let mut devices = phone_and_tablet();
    devices[1].sync();
    send_again(&mut devices[1], "new words");
    devices[1].history.delete_for_me(&id()).unwrap();
    settle(&mut devices);
    for device in &devices {
        assert_eq!(texts(device, &alice()), ["new words"]);
    }
}

#[test]
fn a_group_takes_the_id_of_a_message_filed_apart() {
    let mut devices = phone_and_tablet();
    send_again(&mut devices[1], "new words");
    settle(&mut devices);
    let shown = devices[0].history.messages(&alice(), None, 9).unwrap();
    let new = shown[1].message.id();
    assert_ne!(new, "1");
    assert_eq!(hex::decode(new).unwrap().len(), 16);
}

fn edit_again(device: &mut Device, text: &str) {
    let by = device.author(member(ALICE));
    device.observe(Observed::Edit {
        conversation: alice(),
        by,
        edit_id: "e".into(),
        message_id: "1".into(),
        text: text.into(),
    });
}

#[test]
fn another_edit_under_the_id_of_an_old_one_is_not_as_old() {
    let mut phone = Device::first();
    send_again(&mut phone, "old");
    edit_again(&mut phone, "edited");
    phone.sync();
    phone.now += 30 * DAY_MS;
    let mut tablet = Device::beside(&phone, 2);
    tablet.now = phone.now;
    send_again(&mut tablet, "old");
    edit_again(&mut tablet, "edited late");
    let mut devices = [phone, tablet];
    settle(&mut devices);
    for device in &devices {
        assert_eq!(texts(device, &alice()), ["edited"]);
    }
}

#[test]
fn words_never_take_the_time_of_other_words() {
    let phone = Device::first();
    let devices = [0, 14, 28].map(|minutes| {
        let mut device = Device::beside(&phone, minutes as u8 + 2);
        device.now = START + minutes * MINUTE;
        send_again(&mut device, &format!("at {minutes}"));
        device
    });
    let [first, second, third] = devices;
    let mut devices = [second, third, first];
    settle(&mut devices);
    for device in &devices {
        for message in device.history.messages(&alice(), None, 9).unwrap() {
            let minutes = (message.recorded_at_ms - START) / MINUTE;
            assert_eq!(line(&message), format!("at {minutes}"));
        }
    }
}

const OLD_PHOTO: [u8; 500] = [7; 500];
const NEW_PHOTO: [u8; 500] = [8; 500];

fn gets_photo(device: &mut Device, text: &str, photo: &[u8], is_kept: bool) {
    let content = Content::Text {
        text: text.into(),
        reply: None,
        link_preview: None,
        preview_image: None,
        attachments: vec![relay_attachment("beach.jpg", photo)],
    };
    device.gets_content(alice(), member(ALICE), "1", content);
    if is_kept {
        let mut source = photo;
        device
            .history
            .keep_attachment(&id(), 0, &mut source)
            .unwrap();
    }
}

/// The text of each message with its photo, if there is a copy.
fn photos(device: &mut Device) -> Vec<(String, Option<Vec<u8>>)> {
    let shown = device.history.messages(&alice(), None, 9).unwrap();
    let mut photos = Vec::new();
    for message in shown {
        let missing = device.history.missing_media(&message.message, 0);
        let copy = missing.ok().map(|missing| {
            let mut copy = Vec::new();
            device
                .syncer()
                .fetch_media(&message.message, 0, missing)
                .unwrap();
            device
                .history
                .open_attachment(&message.message, 0, &mut copy)
                .unwrap();
            copy
        });
        photos.push((line(&message), copy));
    }
    photos.sort();
    photos
}

/// Copies are chosen by random bytes where nothing else decides, so each case
/// runs several times.
#[test]
fn each_message_keeps_its_own_photo() {
    for run in 0..32 {
        let is_old_kept = run % 2 == 0;
        let mut phone = Device::first();
        gets_photo(&mut phone, "old", &OLD_PHOTO, is_old_kept);
        let mut tablet = Device::beside(&phone, 2);
        tablet.now += 30 * DAY_MS;
        gets_photo(&mut tablet, "new", &NEW_PHOTO, true);
        let is_new_first = run % 4 < 2;
        let mut devices = if is_new_first {
            tablet.sync();
            phone.keys.arrive();
            vec![phone, tablet]
        } else {
            phone.sync();
            tablet.keys.arrive();
            vec![tablet, phone]
        };
        settle(&mut devices);
        let mut new = Device::beside(&devices[0], 3);
        new.sync();
        devices.push(new);
        for device in &mut devices {
            let expected = [
                ("new".into(), Some(NEW_PHOTO.to_vec())),
                ("old".into(), is_old_kept.then(|| OLD_PHOTO.to_vec())),
            ];
            assert_eq!(photos(device), expected, "run {run}");
        }
    }
}

fn old_photo_and_new_photo() -> [Device; 2] {
    let mut phone = Device::first();
    gets_photo(&mut phone, "old", &OLD_PHOTO, true);
    let mut tablet = Device::beside(&phone, 2);
    tablet.now += 30 * DAY_MS;
    gets_photo(&mut tablet, "new", &NEW_PHOTO, true);
    [phone, tablet]
}

fn both_photos() -> Vec<(String, Option<Vec<u8>>)> {
    vec![
        ("new".into(), Some(NEW_PHOTO.to_vec())),
        ("old".into(), Some(OLD_PHOTO.to_vec())),
    ]
}

#[test]
fn the_order_in_the_store_does_not_matter_to_a_photo() {
    for is_reversed in [false, true] {
        let [mut phone, mut tablet] = old_photo_and_new_photo();
        phone.sync();
        let mut entries = phone.store.entries();
        if is_reversed {
            entries.reverse();
        }
        phone.store.replace(entries);
        drop(phone);
        tablet.keys.arrive();
        while tablet.sync().more {}
        tablet.sync();
        assert_eq!(photos(&mut tablet), both_photos(), "{is_reversed}");
    }
}

#[test]
fn a_photo_written_over_in_the_store_takes_the_place_of_none() {
    let [mut phone, tablet] = old_photo_and_new_photo();
    phone.sync();
    let media = FactId::media_of(id().fact_id(), 0);
    let new_copy = tablet.history.rows().get(media).unwrap().unwrap();
    let key = EntryKeys::of(&phone.keys.all().unwrap()[0]);
    let entry = key.seal(media, &new_copy.fact.encode()).unwrap();
    phone.store.put(&[entry]).unwrap();
    phone.sync();
    assert_eq!(photos(&mut phone), both_photos()[1..]);
    let mut third = Device::beside(&phone, 3);
    third.sync();
    assert_eq!(photos(&mut third), [("old".into(), None)]);
}

/// Three devices got two photos under one id minutes apart, and each keeps a
/// copy of its own.
#[test]
fn devices_with_different_photos_stop_writing() {
    for run in 0..24 {
        let phone = Device::first();
        let mut devices: Vec<_> = [(0, &OLD_PHOTO), (5, &NEW_PHOTO), (10, &OLD_PHOTO)]
            .into_iter()
            .enumerate()
            .map(|(at, (minutes, photo))| {
                let mut device = Device::beside(&phone, at as u8 + 2);
                device.now = START + minutes * MINUTE;
                gets_photo(&mut device, &format!("{}", photo[0]), photo, true);
                device
            })
            .collect();
        settle(&mut devices);
        let before = devices[0].store.writes();
        for _ in 0..3 {
            for device in &mut devices {
                device.sync();
            }
        }
        assert_eq!(devices[0].store.writes(), before, "run {run}");
    }
}

/// The contact also uses the ids under which history files things apart.
#[test]
fn ids_that_a_contact_guesses_lead_no_further() {
    let mut devices = phone_and_tablet();
    let mut message = "1".to_string();
    let mut edit = "e".to_string();
    let by = devices[0].author(member(ALICE));
    for n in 0..200 {
        let device = &mut devices[0];
        let reused = MessageFact {
            reference: MessageRef::direct(member(ALICE), &message),
            mine: false,
            group_person: None,
            conversation: alice(),
            recorded_at_ms: 0,
            sent_at_ms: 0,
            content: text_content("words"),
        };
        message = set_apart(&reused).reference.id().to_owned();
        let taken = text_content(&format!("taken {n}"));
        device.gets_content(alice(), member(ALICE), &message, taken);
        let reused = EditFact {
            target: id(),
            from: member(ALICE),
            edit_id: edit,
            recorded_at_ms: 0,
            text: "words".into(),
        };
        edit = set_edit_apart(&reused).edit_id;
        device.observe(Observed::Edit {
            conversation: alice(),
            by,
            edit_id: edit.clone(),
            message_id: "1".into(),
            text: format!("taken {n}"),
        });
    }
    send_again(&mut devices[1], "words");
    edit_again(&mut devices[1], "words");
    settle(&mut devices);
    for device in &devices {
        let shown = device.history.messages(&alice(), None, 900).unwrap();
        assert_eq!(shown.len(), 201);
        assert_eq!(line(&shown[0]), "old");
    }
}

/// The id that a message of Alice has once filed apart.
fn id_apart(id: &str, words: &str) -> String {
    let message = MessageFact {
        reference: MessageRef::direct(member(ALICE), id),
        mine: false,
        group_person: None,
        conversation: alice(),
        recorded_at_ms: 0,
        sent_at_ms: 0,
        content: text_content(words),
    };
    set_apart(&message).reference.id().to_owned()
}

#[test]
fn the_older_words_get_an_id_that_a_contact_guesses() {
    for is_deleted in [false, true] {
        let mut phone = Device::first();
        send_again(&mut phone, "first");
        phone.sync();
        let mut tablet = Device::beside(&phone, 2);
        tablet.now += 10 * DAY_MS;
        send_again(&mut tablet, "second");
        tablet.now += 30 * DAY_MS;
        let guessed = id_apart("1", "second");
        tablet.gets_content(alice(), member(ALICE), &guessed, text_content("third"));
        if is_deleted {
            delete(&mut tablet, alice(), ALICE, &guessed);
        }
        let mut devices = [phone, tablet];
        settle(&mut devices);
        for device in &devices {
            let shown = texts(device, &alice());
            assert_eq!(shown[..2], ["first", "second"], "{is_deleted}");
        }
    }
}

#[test]
fn what_a_device_tells_hides_no_words_filed_apart() {
    let mut tablet = Device::first();
    tablet.gets_content(alice(), member(ALICE), "1", text_content("old"));
    let guessed = id_apart("1", "new words");
    let told = told(alice(), ALICE, &guessed, START);
    lie(&mut tablet, &Device::first(), vec![told]);
    tablet.now += 30 * DAY_MS;
    send_again(&mut tablet, "new words");
    assert_eq!(texts(&tablet, &alice()), ["old", "new words"]);
}

/// A client before 0.24.1 keeps a copy without saying what it is of.
#[test]
fn a_copy_that_does_not_say_what_it_is_of_loses_no_photo() {
    for is_ours_older in [false, true] {
        let mut phone = Device::first();
        gets_photo(&mut phone, "old", &OLD_PHOTO, true);
        phone.sync();
        let media = FactId::media_of(id().fact_id(), 0);
        let mut held = phone.history.rows().get(media).unwrap().unwrap();
        let HistoryFact::Media(copy) = &mut held.fact else {
            panic!("a photo was kept");
        };
        copy.original = None;
        if is_ours_older {
            phone.history.rows().put(&held).unwrap();
            phone.syncer().restart().unwrap();
        } else {
            let key = EntryKeys::of(&phone.keys.all().unwrap()[0]);
            let entry = key.seal(media, &held.fact.encode()).unwrap();
            phone.store.put(&[entry]).unwrap();
        }
        settle(std::slice::from_mut(&mut phone));
        assert_eq!(phone.store.media_ids().len(), 1);
        let new = Device::beside(&phone, 2);
        for mut device in [phone, new] {
            device.sync();
            assert_eq!(photos(&mut device), both_photos()[1..], "{is_ours_older}");
        }
    }
}

#[test]
fn words_filed_apart_reach_a_new_device_from_one_that_had_not_sent_them() {
    let mut phone = Device::first();
    send_again(&mut phone, "first");
    let mut tablet = Device::beside(&phone, 2);
    for device in [&mut phone, &mut tablet] {
        device.now = START + DAY_MS;
        send_again(device, "second");
    }
    tablet.sync();
    phone.keys.arrive();
    phone.sync();
    phone.sync();
    let mut new = Device::beside(&phone, 3);
    new.sync();
    assert_eq!(texts(&new, &alice()), ["first", "second"]);
}

#[test]
fn a_photo_goes_when_its_words_were_deleted_where_they_were_filed_apart() {
    let mut phone = Device::first();
    gets_photo(&mut phone, "old", &OLD_PHOTO, false);
    let mut tablet = Device::beside(&phone, 2);
    let mut third = Device::beside(&phone, 3);
    tablet.now += 30 * DAY_MS;
    third.now = tablet.now;
    gets_photo(&mut tablet, "new", &NEW_PHOTO, true);
    let content = tablet.history.rows().message(id().fact_id());
    let content = content.unwrap().unwrap().content;
    phone.now = tablet.now;
    phone.gets_content(alice(), member(ALICE), "1", content);
    let shown = phone.history.messages(&alice(), None, 9).unwrap();
    phone.history.delete_for_me(&shown[1].message).unwrap();
    phone.sync();
    let key = EntryKeys::of(&phone.keys.all().unwrap()[0]);
    let mut entries = phone.store.entries();
    entries.retain(|entry| entry.name != key.name(id().fact_id()));
    phone.store.replace(entries);
    tablet.keys.arrive();
    tablet.sync();
    let mut devices = [phone, tablet, third];
    settle(&mut devices);
    for device in &devices {
        let count = |sql| device.history.db.query_row(sql, [], |row| row.get(0));
        let chunks: i64 = count("SELECT count(*) FROM media").unwrap();
        assert_eq!(chunks, 0);
    }
}

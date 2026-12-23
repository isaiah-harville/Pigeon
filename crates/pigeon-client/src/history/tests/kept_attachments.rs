// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! History's own copies of attachments.

use super::*;

const PHOTO: u8 = 0x5a;

/// The sender seals a photo once, so each device gets the same content.
fn photo_message(size: usize) -> (Content, Vec<u8>) {
    let photo = vec![PHOTO; size];
    let content = Content::Text {
        text: String::new(),
        reply: None,
        link_preview: None,
        preview_image: None,
        attachments: vec![relay_attachment("beach.jpg", &photo)],
    };
    (content, photo)
}

fn with_photo(device: &mut Device, size: usize) -> (MessageRef, Vec<u8>) {
    let (content, photo) = photo_message(size);
    device.gets_content(chat_with(ALICE), member(ALICE), "1", content);
    (MessageRef::direct(member(ALICE), "1"), photo)
}

fn open(device: &mut Device, message: &MessageRef) -> Result<Vec<u8>, HistoryError> {
    let mut out = Vec::new();
    let missing = device.history.missing_media(message, 0)?;
    device.syncer().fetch_media(message, 0, missing)?;
    device.history.open_attachment(message, 0, &mut out)?;
    Ok(out)
}

#[test]
fn a_kept_photo_reaches_a_new_device_and_shares_no_bytes_with_the_relays_copy() {
    let mut phone = Device::first();
    let size = pigeon_core::CHUNK_BYTES + 1_000;
    let (message, photo) = with_photo(&mut phone, size);
    assert!(matches!(
        open(&mut phone, &message),
        Err(HistoryError::MediaMissing)
    ));
    phone
        .history
        .keep_attachment(&message, 0, &mut photo.as_slice())
        .unwrap();
    phone.sync();
    let kept = phone.store.media_ids();
    assert_eq!(kept.len(), 2);
    let on_relay = relay_attachment("beach.jpg", &photo);
    for locator in on_relay.pointer().chunk_locators() {
        assert!(!kept.contains(locator));
    }

    let mut tablet = Device::beside(&phone, 2);
    tablet.sync();
    assert!(open(&mut tablet, &message).unwrap() == photo);
    *tablet.store.fail_after.lock().unwrap() = Some(0);
    assert!(
        open(&mut tablet, &message).unwrap() == photo,
        "now it is here"
    );
}

#[test]
fn a_photo_goes_with_its_message_from_every_place() {
    let mut phone = Device::first();
    let (message, photo) = with_photo(&mut phone, 5_000);
    phone
        .history
        .keep_attachment(&message, 0, &mut photo.as_slice())
        .unwrap();
    phone.sync();
    let mut tablet = Device::beside(&phone, 2);
    tablet.sync();
    open(&mut tablet, &message).unwrap();
    phone.history.delete_for_me(&message).unwrap();
    let mut devices = [phone, tablet];
    settle(&mut devices);
    assert!(devices[0].store.media_ids().is_empty());
    for device in &devices {
        let left: i64 = device
            .history
            .db
            .query_row("SELECT count(*) FROM media", [], |row| row.get(0))
            .unwrap();
        assert_eq!(left, 0);
    }
}

#[test]
fn two_devices_that_kept_one_photo_agree_on_one_copy() {
    let mut phone = Device::first();
    let mut tablet = Device::beside(&phone, 2);
    let (content, photo) = photo_message(5_000);
    let message = MessageRef::direct(member(ALICE), "1");
    for device in [&mut phone, &mut tablet] {
        device.gets_content(chat_with(ALICE), member(ALICE), "1", content.clone());
    }
    for device in [&mut phone, &mut tablet] {
        device
            .history
            .keep_attachment(&message, 0, &mut photo.as_slice())
            .unwrap();
    }
    let mut devices = [phone, tablet];
    settle(&mut devices);
    assert_eq!(devices[0].store.media_ids().len(), 1);
    for device in &mut devices {
        assert!(open(device, &message).unwrap() == photo);
    }
}

#[test]
fn a_copy_that_ends_early_keeps_nothing() {
    let mut phone = Device::first();
    let (message, photo) = with_photo(&mut phone, 5_000);
    let short = phone
        .history
        .keep_attachment(&message, 0, &mut &photo[..100]);
    assert!(matches!(short, Err(HistoryError::Io(_))));
    assert!(matches!(
        open(&mut phone, &message),
        Err(HistoryError::MediaMissing)
    ));
    assert!(matches!(
        phone
            .history
            .keep_attachment(&message, 1, &mut photo.as_slice()),
        Err(HistoryError::NotHeld)
    ));
}

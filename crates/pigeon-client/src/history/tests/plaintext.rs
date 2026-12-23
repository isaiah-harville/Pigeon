// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Nothing a person wrote, and nobody's id, is readable where history is kept.

use super::*;

const SECRETS: [&str; 12] = [
    "zebra-first-text",
    "zebra-edited-text",
    "zebra-group-text",
    "zebra-reaction",
    "zebra-file-name",
    "zebra-contact",
    "zebra-group-name",
    "zebra-directory",
    "zebra-quote",
    "zebra-deleted-text",
    "zebra-link-title",
    "zebra-send-in-progress",
];

#[test]
fn no_plaintext_is_in_the_store_or_in_any_file_on_this_device() {
    let mut phone = Device::first();
    let id = "6F9619FF-8B86-4D01-B42D-00CF4FC964FF";
    phone.gets_content(
        chat_with(ALICE),
        member(ALICE),
        id,
        Content::Text {
            text: SECRETS[0].into(),
            reply: Some(Reply {
                message_id: String::new(),
                quote: SECRETS[8].into(),
            }),
            link_preview: Some(crate::event::LinkPreview {
                url: "https://zebra.example".into(),
                title: SECRETS[10].into(),
                site_name: String::new(),
                description: String::new(),
            }),
            preview_image: None,
            attachments: vec![relay_attachment(SECRETS[4], &[0x5a; 4_000])],
        },
    );
    let message = MessageRef::direct(member(ALICE), id);
    phone
        .history
        .keep_attachment(&message, 0, &mut [0x5a; 4_000].as_slice())
        .unwrap();
    phone.gets_edit(ALICE, member(ALICE), "e", id, SECRETS[1]);
    phone.gets(ALICE, member(ALICE), "deleted", SECRETS[9]);
    phone.gets_deletion(ALICE, member(ALICE), "deleted");
    phone.gets_content(
        Conversation::Group([0x77; 32]),
        member(BOB),
        "g",
        text_content(SECRETS[2]),
    );
    phone.observe(Observed::Reaction {
        conversation: chat_with(ALICE),
        by: phone.author(member(ALICE)),
        reaction_id: "r".into(),
        message_id: id.into(),
        emoji: Some(SECRETS[3].into()),
    });
    phone.observe(Observed::GroupName {
        group: [0x77; 32],
        name: SECRETS[6].into(),
    });
    let contact = ContactFact {
        person: PersonId::Device(member(ALICE)),
        writer: member(1),
        updated_at_ms: 0,
        name: SECRETS[5].into(),
        card: SECRETS[5].into(),
        blocked: false,
        vouched: Some((SECRETS[7].into(), "alice".into())),
        joined: false,
    };
    let now = phone.now;
    phone
        .history
        .record_contacts(&member(1), vec![contact], now)
        .unwrap();
    phone.history.mark_read([message]).unwrap();
    phone.history.begin_send(SECRETS[11].as_bytes()).unwrap();
    phone.sync();
    assert!(phone.store.entries().len() >= 9);

    let mut places = vec![(
        "the store".to_owned(),
        serde_json::to_vec(&phone.store.entries()).unwrap(),
    )];
    for entry in phone.store.entries() {
        places.push(("a stored entry".into(), entry.bytes));
    }
    for chunk in phone.store.media_ids() {
        let bytes = phone.store.media(&chunk).unwrap().unwrap();
        places.push(("stored media".into(), bytes));
    }
    let mut files = 0;
    for file in std::fs::read_dir(phone.dir.path()).unwrap() {
        let path = file.unwrap().path();
        places.push((path.display().to_string(), std::fs::read(&path).unwrap()));
        files += 1;
    }
    assert!(files >= 2, "the database and its log");

    let mut needles: Vec<Vec<u8>> = SECRETS.iter().map(|s| s.as_bytes().to_vec()).collect();
    needles.push(b"zebra".to_vec());
    needles.push(id.as_bytes().to_vec());
    needles.push(vec![ALICE; 16]);
    needles.push(vec![BOB; 16]);
    needles.push(vec![0x77; 16]);
    needles.push(vec![0x5a; 16]);
    for (place, bytes) in &places {
        for needle in &needles {
            assert!(
                !bytes.windows(needle.len()).any(|window| window == needle),
                "{:?} is readable in {place}",
                String::from_utf8_lossy(needle)
            );
        }
    }
}

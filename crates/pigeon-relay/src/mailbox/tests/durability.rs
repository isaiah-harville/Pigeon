// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

use super::*;

#[tokio::test]
async fn published_envelopes_survive_a_restart_until_acked() {
    let dir = tempfile::tempdir().unwrap();
    let now = crate::clock::now();
    let stored_id = {
        let st = durable_state(dir.path(), 100, now);
        let ServerMsg::Published { id, .. } = publish(&st, addr(1), "b25l".into()) else {
            panic!("expected a publish receipt")
        };
        id
    };

    let st = durable_state(dir.path(), 100, now);
    let mut reader = read_mailbox(&st, &addr(1), 1);
    let envelope = reader.next().await.unwrap();
    assert_eq!(envelope["id"], stored_id.as_str());
    assert_eq!(envelope["ciphertext"], "b25l");

    st.mailbox.ack(&addr(1), &stored_id);
    drop(st);
    let st = durable_state(dir.path(), 100, now);
    let mut reader = read_mailbox(&st, &addr(1), 1);
    assert!(
        received(&mut reader).await.is_empty(),
        "an acked envelope came back after restart"
    );
}

#[tokio::test]
async fn expired_envelopes_are_not_restored() {
    let dir = tempfile::tempdir().unwrap();
    let now = crate::clock::now();
    {
        let st = durable_state(dir.path(), 100, now);
        publish(&st, addr(1), "b25l".into());
    }
    let st = durable_state(dir.path(), 100, now + 7200);
    let mut reader = read_mailbox(&st, &addr(1), 1);
    assert!(received(&mut reader).await.is_empty());
}

#[test]
fn a_restart_with_lower_limits_keeps_accepted_mail_and_refuses_more() {
    let dir = tempfile::tempdir().unwrap();
    let now = crate::clock::now();
    {
        let st = durable_state(dir.path(), 100, now);
        for index in 0..5 {
            publish(&st, addr(1), format!("{index}"));
        }
        publish(&st, addr(2), "b25l".into());
    }
    for _ in 0..2 {
        let st = durable_state(dir.path(), 2, now);
        assert_eq!(queue_len(&st, &addr(1)), 5);
        assert_eq!(queue_len(&st, &addr(2)), 1);
        assert!(refused(&publish(&st, addr(1), "more".into())));
    }
}

#[test]
fn mail_an_older_relay_kept_under_an_uppercase_address_reaches_its_mailbox() {
    let dir = tempfile::tempdir().unwrap();
    let now = crate::clock::now();
    let journal = crate::durable::MailboxJournal::open(dir.path()).unwrap();
    let record = crate::durable::MailboxEnvelopeRecord {
        mailbox: addr(0xab).to_uppercase(),
        id: "0000000000000007".into(),
        ciphertext: "b25l".into(),
        timestamp: now,
    };
    journal.deposit(&record).unwrap();
    drop(journal);
    let st = durable_state(dir.path(), 100, now);
    assert_eq!(queue_len(&st, &addr(0xab)), 1);
    st.mailbox.ack(&addr(0xab), &record.id);
    drop(st);
    let st = durable_state(dir.path(), 100, now);
    assert_eq!(mailbox_count(&st), 0);
}

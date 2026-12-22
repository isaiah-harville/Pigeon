// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

use super::*;

#[test]
fn an_event_from_a_contact_the_core_dropped_can_still_be_acknowledged() {
    let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (mut alice, mut bob) = paired(a_dir.path(), b_dir.path());
    send_unread(&mut alice, &mut bob, "unread");
    let member = alice.member_id();
    bob.execute(ClientCommand::remove_pairwise_contact("removed", member).unwrap())
        .unwrap();

    assert_eq!(drain(&mut bob).len(), 1);
    assert!(bob.next_event().unwrap().is_none());
}

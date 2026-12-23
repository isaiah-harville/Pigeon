// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! The connection to a mailbox the group left.

use super::super::connection::{Access, Operation};
use super::super::plan::Target;
use super::super::wire::ServerFrame;
use super::connection::{connection, entries};
use super::*;

#[test]
fn a_mailbox_the_group_left_gives_its_messages_and_takes_nothing() {
    let mut connection = connection();
    connection.connected(Access::Full);
    assert_eq!(connection.next(), Some(Operation::FetchMessages));
    connection.on_frame(entries(&[])).unwrap();
    connection.applied(None);
    let former = Target {
        is_former: true,
        ..connection.target.clone()
    };
    connection.sync(Some(former), vec![append("a")]);
    assert!(!connection.needs_confirmation());
    assert_eq!(connection.next(), None, "no order fetch and no append");
    connection.on_frame(ServerFrame::Wake).unwrap();
    assert_eq!(connection.next(), Some(Operation::FetchMessages));
    connection.on_frame(entries(&[4])).unwrap();
    connection.applied(Some(4));
    assert_eq!(connection.next(), Some(Operation::Advance(4)));
    connection.on_frame(ServerFrame::Ok).unwrap();
    assert_eq!(connection.next(), Some(Operation::FetchMessages));
    connection.on_frame(entries(&[])).unwrap();
    connection.applied(None);
    assert_eq!(connection.next(), None);

    connection.disconnected();
    connection.connected(Access::CatchUp);
    assert_eq!(
        connection.next(),
        None,
        "a replaced capability reads nothing"
    );
    assert!(connection.is_shut_out());
}

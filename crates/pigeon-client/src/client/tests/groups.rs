// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! The groups API in process: what it refuses before the core acts, how
//! core group events reach the host, and a group text's `Sent` event.

use pigeon_core::{SigningKeypair, SigningPublicKey};

use super::coordinator::{create_group, order, pending_item, trio, Coordinator};
use super::group_world::{device, member_ref};
use super::*;
use crate::client::group::group_event;
use crate::event::GroupChange;

const GROUP_RELAY: &str = "wss://groups.relay.example/ws";

fn coordinator() -> SigningPublicKey {
    SigningKeypair::from_seed(&[0x61; 32]).public_key()
}

fn group_error(result: Result<(), ClientError>) -> GroupError {
    match result {
        Err(ClientError::Group(error)) => error,
        other => panic!("expected a group error, got {other:?}"),
    }
}

#[test]
fn a_group_name_the_core_refuses_is_an_invalid_name_error() {
    let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (mut alice, bob) = paired(a_dir.path(), b_dir.path());
    let bob = alice.resolve(bob.name()).unwrap();
    let too_long = "b".repeat(65);
    for name in [
        "",
        " Birds",
        "Birds ",
        "Bi  rds",
        "Bi\u{202e}rds",
        too_long.as_str(),
    ] {
        assert_eq!(
            group_error(alice.create_group(
                name,
                std::slice::from_ref(&bob),
                GROUP_RELAY,
                coordinator()
            )),
            GroupError::InvalidName,
            "{name:?}"
        );
    }
    assert!(alice.groups().unwrap().is_empty());
    assert!(
        alice.pending_deposits().unwrap().is_empty(),
        "no join request left"
    );
}

#[test]
fn a_roster_or_relay_the_group_cannot_have_is_refused_by_name() {
    let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (d_dir, e_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (mut alice, bob) = paired(a_dir.path(), b_dir.path());
    let bob = alice.resolve(bob.name()).unwrap();
    let dave = client(d_dir.path(), "Dave", "wss://d.relay.example/ws");
    let erin = client(e_dir.path(), "Erin", "wss://e.relay.example/ws");
    let dave = alice
        .add_contact(&card::share_link(&dave.card().unwrap()), false)
        .unwrap();
    let erin = alice
        .add_contact(&card::qr_payload(&erin.card().unwrap()), true)
        .unwrap();
    let mut create = |members: &[Contact], relay: &str| {
        group_error(alice.create_group("Birds", members, relay, coordinator()))
    };

    assert_eq!(
        create(&[bob.clone(), bob.clone()], GROUP_RELAY),
        GroupError::DuplicateMember("Bob".into())
    );
    assert_eq!(
        create(&[bob.clone(), dave], GROUP_RELAY),
        GroupError::NotAContact("Dave".into()),
        "an outgoing request is not a contact yet"
    );
    assert_eq!(
        create(&[erin], GROUP_RELAY),
        GroupError::NoChat("Erin".into()),
        "the chat opens with the first exchange"
    );
    assert_eq!(
        create(
            &vec![bob.clone(); pigeon_core::MAX_GROUP_MEMBERS],
            GROUP_RELAY
        ),
        GroupError::TooManyMembers {
            max: pigeon_core::MAX_GROUP_MEMBERS
        }
    );
    assert_eq!(
        create(&[bob], "http://groups.relay.example"),
        GroupError::InvalidRelay
    );
    assert!(alice.groups().unwrap().is_empty());
}

#[test]
fn group_events_reach_the_host_and_this_devices_own_texts_do_not() {
    let me = SigningKeypair::from_seed(&[1; 32]).public_key();
    let them = SigningKeypair::from_seed(&[2; 32]).public_key();
    let hex_of = |key: &SigningPublicKey| hex::encode(MemberId::of(key).as_bytes());
    let group_id = vec![7; 32];
    use proto::app_event::Body;

    let dropped = Body::GroupInviteeNotAdded(proto::GroupInviteeNotAdded {
        group_id: group_id.clone(),
        invitee_identity: them.to_vec(),
        reason: "invalid key".into(),
        epoch: 3,
    });
    assert_eq!(
        group_event(dropped, &device(me)),
        Some(EventBody::GroupInviteeNotAdded {
            group_id: hex::encode(&group_id),
            member: hex_of(&them),
            reason: "invalid key".into(),
        })
    );

    let text = |sender: &SigningPublicKey| {
        Body::GroupMessageReceived(proto::GroupMessageReceived {
            sender_person_id: Vec::new(),
            group_id: group_id.clone(),
            message_id: "0".repeat(32),
            sender_identity: sender.to_vec(),
            body: b"hello".to_vec(),
            reply_to_message_id: String::new(),
            epoch: 3,
            attachments: Vec::new(),
            link_preview: None,
        })
    };
    assert_eq!(group_event(text(&me), &device(me)), None);
    assert!(matches!(
        group_event(text(&them), &device(me)),
        Some(EventBody::GroupMessage { from, text, .. }) if from == member_ref(hex_of(&them)) && text == "hello"
    ));

    let changed = |kind: proto::GroupPolicyChangeKind| {
        Body::GroupPolicyChanged(proto::GroupPolicyChanged {
            kind: kind as i32,
            group_id: group_id.clone(),
            actor_identity: me.to_vec(),
            subject_identity: them.to_vec(),
            name: "Swifts".into(),
            ..Default::default()
        })
    };
    use proto::GroupPolicyChangeKind as Kind;
    let member = hex_of(&them);
    for (kind, change) in [
        (
            Kind::MemberAdded,
            GroupChange::MemberAdded {
                member: member.clone(),
            },
        ),
        (
            Kind::MemberRemoved,
            GroupChange::MemberRemoved {
                member: member.clone(),
            },
        ),
        (
            Kind::MemberLeft,
            GroupChange::MemberLeft {
                member: member.clone(),
            },
        ),
        (
            Kind::AdminPromoted,
            GroupChange::AdminPromoted {
                member: member.clone(),
            },
        ),
        (
            Kind::AdminDemoted,
            GroupChange::AdminDemoted {
                member: member.clone(),
            },
        ),
        (
            Kind::NameChanged,
            GroupChange::Renamed {
                name: "Swifts".into(),
            },
        ),
        (Kind::Dissolved, GroupChange::Dissolved),
    ] {
        assert_eq!(
            group_event(changed(kind), &device(me)),
            Some(EventBody::GroupChanged {
                group_id: hex::encode(&group_id),
                by: hex_of(&me),
                person_id: None,
                change,
            }),
            "{kind:?}"
        );
    }
    assert_eq!(group_event(changed(Kind::Unspecified), &device(me)), None);
    let progress = Body::GroupDeliveryChanged(proto::GroupDeliveryChanged::default());
    assert_eq!(group_event(progress, &device(me)), None);
}

#[test]
fn a_group_texts_sent_event_names_its_id_and_the_core_keeps_it_until_the_host_acks() {
    let dirs = [(); 3].map(|_| tempfile::tempdir().unwrap());
    let (mut alice, mut bob, mut carol) = trio(&dirs);
    let key = SigningKeypair::from_seed(&[0x61; 32]);
    let (group_id, _) = create_group(&mut alice, &mut [&mut bob, &mut carol], &key);
    drain(&mut alice);

    let id = alice
        .send_group_text(&hex::encode(group_id), "hello, birds")
        .unwrap();
    assert!(drain(&mut alice).is_empty(), "a sent text is not echoed");
    let item = pending_item(&alice, proto::OutboundKind::GroupMessage).expect("the text");
    let appending = |client: &mut Client| {
        let (view, _) = client.group_relay_work().unwrap();
        view.pending
            .iter()
            .any(|pending| pending.item_id == item.item_id)
    };
    assert!(appending(&mut alice));

    alice.group_item_delivered(&item.item_id).unwrap();
    assert!(
        !appending(&mut alice),
        "a stored text is not appended again"
    );
    let sent = alice.next_event().unwrap().expect("a Sent event");
    assert_eq!(sent.body, EventBody::Sent { message_id: id });
    assert!(pending_item(&alice, proto::OutboundKind::GroupMessage).is_some());

    alice.ack(&sent.id).unwrap();
    assert_eq!(
        pending_item(&alice, proto::OutboundKind::GroupMessage),
        None
    );
    assert_eq!(alice.next_event().unwrap(), None);
}

#[test]
fn sending_to_a_group_this_device_is_not_in_names_the_group() {
    let dir = tempfile::tempdir().unwrap();
    let mut alice = client(dir.path(), "Alice", "wss://a.relay.example/ws");
    let unknown = hex::encode([9; 32]);
    assert_eq!(
        alice
            .send_group_text(&unknown, "hello")
            .unwrap_err()
            .to_string(),
        GroupError::UnknownGroup(unknown.clone()).to_string()
    );
    assert!(matches!(
        alice.leave_group("not hex"),
        Err(ClientError::Group(GroupError::UnknownGroup(_)))
    ));
    assert!(matches!(
        alice.send_group_reaction(&unknown, &"0".repeat(32), Some("👍")),
        Err(ClientError::Group(GroupError::UnknownGroup(_)))
    ));
}

#[test]
fn a_group_reaction_reaches_the_other_members_and_so_does_removing_it() {
    let dirs = [(); 3].map(|_| tempfile::tempdir().unwrap());
    let (mut alice, mut bob, mut carol) = trio(&dirs);
    let key = SigningKeypair::from_seed(&[0x61; 32]);
    let (group_id, _) = create_group(&mut alice, &mut [&mut bob, &mut carol], &key);
    let group_id = hex::encode(group_id);
    let alice_id = hex::encode(alice.member_id().as_bytes());
    let target = bob.send_group_text(&group_id, "hello, birds").unwrap();
    drain(&mut alice);
    drain(&mut bob);
    let mut relay = |alice: &mut Client, label: &str| {
        let item = pending_item(alice, proto::OutboundKind::GroupMessage).expect("a reaction");
        alice.forget_outbound(&item.item_id).unwrap();
        bob.execute(ClientCommand::apply_group_message(label, item.payload).unwrap())
            .unwrap();
        drain(&mut bob)
    };

    alice
        .send_group_reaction(&group_id, &target, Some("👍"))
        .unwrap();
    assert!(drain(&mut alice).is_empty(), "a reaction is not echoed");
    let liked = relay(&mut alice, "like");
    alice.send_group_reaction(&group_id, &target, None).unwrap();
    let removed = relay(&mut alice, "unlike");

    for (events, emoji) in [(liked, Some("👍")), (removed, None)] {
        assert!(
            matches!(
                events.as_slice(),
                [EventBody::GroupReaction { group_id: id, from, message_id, reaction }]
                    if *id == group_id && *from == member_ref(alice_id.clone()) && *message_id == target
                        && reaction.as_deref() == emoji
            ),
            "{events:?}"
        );
    }
}

#[test]
fn removing_someone_who_has_not_answered_cancels_the_invitation() {
    let dirs = [(); 3].map(|_| tempfile::tempdir().unwrap());
    let (mut alice, mut bob, carol) = trio(&dirs);
    let key = SigningKeypair::from_seed(&[0x61; 32]);
    let (group_id, coordination_id) = create_group(&mut alice, &mut [&mut bob], &key);
    let mut coordinator = Coordinator {
        key,
        coordination_id,
        sequence: 0,
        head: [0; 32],
    };
    order(&mut coordinator, &mut [&mut alice, &mut bob], 0, "created");
    let group_id = hex::encode(group_id);
    let carol = alice.resolve(carol.name()).unwrap();

    assert_eq!(
        group_error(alice.remove_group_member(&group_id, &carol.member_id)),
        GroupError::UnknownMember(carol.member_id.clone())
    );
    alice.add_group_member(&group_id, &carol).unwrap();
    alice.add_group_member(&group_id, &carol).unwrap();
    alice
        .remove_group_member(&group_id, &carol.member_id)
        .unwrap();

    assert_eq!(
        group_error(alice.remove_group_member(&group_id, &carol.member_id)),
        GroupError::UnknownMember(carol.member_id)
    );
}

#[test]
fn a_group_moves_only_to_its_own_relay_and_recovers_on_another() {
    let dirs = [(); 3].map(|_| tempfile::tempdir().unwrap());
    let (mut alice, mut bob, _carol) = trio(&dirs);
    let key = SigningKeypair::from_seed(&[0x61; 32]);
    let same = key.public_key();
    let other = SigningKeypair::from_seed(&[0x62; 32]).public_key();
    let (group_id, coordination_id) = create_group(&mut alice, &mut [&mut bob], &key);
    let mut coordinator = Coordinator {
        key,
        coordination_id,
        sequence: 0,
        head: [0; 32],
    };
    order(&mut coordinator, &mut [&mut alice, &mut bob], 0, "created");
    let group_id = hex::encode(group_id);
    const MOVED: &str = "wss://moved.relay.example/ws";

    assert_eq!(
        group_error(alice.move_group(&group_id, MOVED, other)),
        GroupError::OtherCoordinator
    );
    assert_eq!(
        group_error(alice.move_group(&group_id, "ws://plain.example", same)),
        GroupError::InvalidRelay
    );
    for refused in [
        bob.move_group(&group_id, MOVED, same),
        bob.recover_group(&group_id, MOVED, other),
    ] {
        assert_eq!(group_error(refused), GroupError::NotPermitted);
    }

    alice.move_group(&group_id, MOVED, same).unwrap();
    order(&mut coordinator, &mut [&mut alice, &mut bob], 0, "moved");
    for member in [&alice, &bob] {
        assert_eq!(member.group(&group_id).unwrap().relay_url, MOVED);
    }

    alice
        .recover_group(&group_id, "wss://new.relay.example/ws", other)
        .unwrap();
    let pending = alice.snapshot().unwrap().pending_outbound;
    assert!(
        pending.iter().any(|item| {
            item.kind == proto::OutboundKind::GroupRelayRegistration as i32
                && item.relay_url == "wss://new.relay.example/ws"
        }),
        "the group is registered on the new relay"
    );
}

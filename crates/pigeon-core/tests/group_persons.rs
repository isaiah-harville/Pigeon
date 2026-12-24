// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Groups whose members are persons: who can be in one, and whose messages the
//! devices of one person send (ADR 0018).

mod common;

use common::devices::*;
use common::groups::*;
use pigeon_core::{ClientCommand, Error, wire_proto as proto};
use proto::app_event::Body;

const PHONE: u8 = 1;
const LAPTOP: u8 = 2;
const BEN: u8 = 3;
const BEN_TABLET: u8 = 4;
const ALICE: (&str, &[u8]) = ("alice", &[PHONE, LAPTOP]);
const BEN_ALL: (&str, &[u8]) = ("ben", &[BEN, BEN_TABLET]);

/// Alice's phone makes a group with Ben, and both persons' other devices join.
fn walkers() -> (Groups, pigeon_core::GroupId) {
    let mut world = Groups::of(&[ALICE, BEN_ALL]);
    world.meet(ALICE, BEN_ALL);
    let group = world.create(PHONE, &[BEN]);
    world.sync(1);
    (world, group)
}

#[test]
fn every_device_of_both_people_joins_and_reads_the_group() {
    let (mut world, group) = walkers();
    assert_eq!(
        world.devices.refused.len(),
        0,
        "{:?}",
        world.devices.refused
    );
    for seed in [PHONE, LAPTOP, BEN, BEN_TABLET] {
        assert_eq!(world.members(seed, group), [1, 2, 3, 4], "on {seed}");
        assert!(world.person(seed, group, "alice").is_owner);
        assert!(world.person(seed, group, "ben").is_confirmed);
        assert!(!world.person(seed, group, "ben").needs_sync);
    }

    world.say(BEN_TABLET, group, "from the tablet").unwrap();
    world.settle();
    for seed in [PHONE, LAPTOP, BEN, BEN_TABLET] {
        assert_eq!(world.group_texts(seed), [from("ben", "from the tablet")]);
    }
}

#[test]
fn what_one_device_does_shows_on_the_persons_others() {
    let (mut world, group) = walkers();
    for seed in [PHONE, LAPTOP, BEN, BEN_TABLET] {
        world.devices.events(seed);
    }
    world.say(PHONE, group, "hello").unwrap();
    world.settle();
    let sent = received(&world.devices.events(LAPTOP));
    assert_eq!(sent.sender_person_id, person("alice").to_bytes());
    assert_eq!(sent.sender_identity, root(PHONE).to_vec());

    let target = sent.message_id;
    let edit = target.clone();
    world
        .devices
        .run(LAPTOP, |id| {
            ClientCommand::send_group_edit(id, group, edit, b"hello all".to_vec(), 2)
        })
        .unwrap();
    world.settle();
    for seed in [PHONE, BEN, BEN_TABLET] {
        let edited = world.devices.events(seed).into_iter().find_map(|event| {
            let Body::GroupMessageEdited(edited) = event else {
                return None;
            };
            Some((edited.target_message_id, edited.sender_person_id))
        });
        let expected = (target.clone(), person("alice").to_bytes());
        assert_eq!(edited, Some(expected), "on {seed}");
    }
}

#[test]
fn a_message_is_delivered_once_a_device_of_each_other_person_has_it() {
    let (mut world, group) = walkers();
    world.devices.events(PHONE);
    world.say(PHONE, group, "hello").unwrap();
    world.settle();
    for seed in [LAPTOP, BEN] {
        world
            .devices
            .run(seed, |id| {
                ClientCommand::flush_group_acknowledgements(id, None)
            })
            .unwrap();
    }
    world.settle();

    let last = world.devices.events(PHONE).into_iter().filter_map(|event| {
        let Body::GroupDeliveryChanged(change) = event else {
            return None;
        };
        Some((
            change.state(),
            change.delivered_count,
            change.intended_count,
        ))
    });
    let last: Vec<_> = last.collect();
    assert_eq!(
        last,
        [
            (proto::GroupDeliveryState::Sending, 0, 1),
            (proto::GroupDeliveryState::Delivered, 1, 1)
        ]
    );
}

#[test]
fn an_admin_acts_from_any_of_their_devices() {
    let (mut world, group) = walkers();
    world
        .devices
        .run(LAPTOP, |id| {
            ClientCommand::rename_group(id, group, "Hikers")
        })
        .unwrap();
    world.settle();
    for seed in [PHONE, BEN_TABLET] {
        let refused = &world.devices.refused;
        assert!(refused.is_empty(), "{refused:?}");
        let name = world.group(seed, group).unwrap().name;
        assert_eq!(name, "Hikers", "on {seed}");
    }
    let refused = world.devices.run(BEN_TABLET, |id| {
        ClientCommand::rename_group(id, group, "Runners")
    });
    assert!(matches!(refused, Err(Error::GroupPolicy(_))));

    world
        .devices
        .run(LAPTOP, |id| {
            ClientCommand::remove_group_member(id, group, root(BEN_TABLET))
        })
        .unwrap();
    world.settle();
    assert_eq!(world.members(PHONE, group), [PHONE, LAPTOP]);
}

/// Alice's phone, and Ben on a client that knows no directory.
fn with_a_plain_member() -> Groups {
    let mut world = Groups::of(&[ALICE, ("ben", &[BEN])]);
    world.meet(ALICE, ("ben", &[BEN]));
    world.devices.relaunch(BEN, None);
    world
}

#[test]
fn a_member_who_knows_no_directory_keeps_it_a_group_of_devices() {
    let mut world = with_a_plain_member();
    let group = world.create(PHONE, &[BEN]);
    for seed in [PHONE, BEN] {
        let state = world.group(seed, group).unwrap();
        assert!(state.persons.is_empty());
        assert_eq!(world.members(seed, group), [PHONE, BEN]);
    }
    world.sync(1);
    assert_eq!(world.members(BEN, group), [PHONE, BEN]);

    world
        .devices
        .run(PHONE, |id| {
            ClientCommand::add_group_member(id, group, root(LAPTOP))
        })
        .unwrap();
    world.settle();
    world.say(LAPTOP, group, "from the laptop").unwrap();
    world.settle();
    assert_eq!(world.members(BEN, group), [PHONE, LAPTOP, BEN]);
    let texts = world.group_texts(BEN);
    assert_eq!(texts, [(Vec::new(), "from the laptop".to_owned())]);
}

#[test]
fn a_group_of_persons_says_why_it_cannot_take_such_a_member() {
    let mut world = with_a_plain_member();
    let group = world.create(PHONE, &[]);
    assert!(!world.group(PHONE, group).unwrap().persons.is_empty());
    world.devices.events(PHONE);
    world
        .devices
        .run(PHONE, |id| {
            ClientCommand::add_group_member(id, group, root(BEN))
        })
        .unwrap();
    world.settle();

    let reasons: Vec<_> = world
        .devices
        .events(PHONE)
        .into_iter()
        .filter_map(|event| match event {
            Body::GroupInviteeNotAdded(refused) => Some(refused.reason),
            _ => None,
        })
        .collect();
    assert_eq!(reasons.len(), 1);
    assert!(reasons[0].contains("single devices"), "{reasons:?}");
    assert_eq!(world.members(PHONE, group), [PHONE]);
    world.say(PHONE, group, "still works").unwrap();
}

fn received(events: &[Body]) -> proto::GroupMessageReceived {
    let text = events.iter().find_map(|event| match event {
        Body::GroupMessageReceived(received) => Some(received.clone()),
        _ => None,
    });
    text.expect("a group message")
}

#[test]
fn a_read_receipt_reaches_the_sender_and_the_readers_own_devices() {
    let (mut world, group) = walkers();
    for seed in [PHONE, LAPTOP, BEN, BEN_TABLET] {
        world.devices.events(seed);
    }
    world.say(PHONE, group, "hello").unwrap();
    world.settle();
    let sent = received(&world.devices.events(BEN));
    let message = (root(PHONE), sent.message_id.clone());
    world
        .devices
        .run(BEN, |id| {
            ClientCommand::send_group_read_receipts(id, group, vec![message])
        })
        .unwrap();
    world
        .devices
        .run(BEN, |id| ClientCommand::send_group_typing(id, group, true))
        .unwrap();
    world.settle();
    for (seed, sees_typing) in [(PHONE, true), (LAPTOP, true), (BEN_TABLET, false)] {
        let events = world.devices.events(seed);
        let read = events.iter().find_map(|event| match event {
            Body::GroupMessagesRead(read) => Some(read),
            _ => None,
        });
        let read = read.unwrap_or_else(|| panic!("no receipt on {seed}"));
        assert_eq!(read.reader_person_id, person("ben").to_bytes());
        assert_eq!(read.message_ids, [sent.message_id.as_str()]);
        let is_typing = |event: &Body| matches!(event, Body::GroupTypingChanged(_));
        assert_eq!(events.iter().any(is_typing), sees_typing, "on {seed}");
    }
}

#[test]
fn an_older_group_ignores_the_proof_of_a_device_change() {
    let kinds: [fn(&mut proto::GroupMutationCandidate); 3] = [
        |candidate| {
            let list = common::directory::list("ben", 1, &[(BEN, 1)]);
            let key = pigeon_core::SigningKeypair::from_seed(&[77; 32]);
            candidate.device_lists = vec![proto::GroupListEvidence {
                signed_list: list.sign(&key).encode(),
                signer_id: vec![7; 32],
                ..Default::default()
            }];
        },
        |candidate| candidate.device_lists = vec![Default::default(); 200],
        |candidate| candidate.device_rejection = Some(Default::default()),
    ];
    for tamper in kinds {
        let cara: (&str, &[u8]) = ("cara", &[6]);
        let mut world = Groups::of(&[ALICE, ("ben", &[BEN]), cara]);
        world.meet(ALICE, ("ben", &[BEN]));
        world.meet(ALICE, cara);
        world.devices.relaunch(6, None);
        let group = world.create(PHONE, &[BEN, 6]);
        world.tamper = Some(tamper);
        world
            .devices
            .run(PHONE, |id| ClientCommand::rename_group(id, group, "Hikers"))
            .unwrap();
        world.settle();
        for seed in [BEN, 6] {
            let state = world.group(seed, group).unwrap();
            assert_eq!(state.name, "Hikers", "on {seed}");
            assert!(state.held_commit.is_none());
        }
    }
}

#[test]
fn a_member_who_cannot_be_added_takes_no_one_with_them() {
    let cara: (&str, &[u8]) = ("cara", &[6]);
    let mut world = Groups::of(&[ALICE, ("ben", &[BEN]), cara]);
    world.meet(ALICE, ("ben", &[BEN]));
    world.meet(ALICE, cara);
    world.devices.relaunch(BEN, None);
    let group = world.create(PHONE, &[]);
    world.settle();
    world.slow.push(PHONE);
    let add = |world: &mut Groups, seed| {
        world
            .devices
            .run(PHONE, |id| {
                ClientCommand::add_group_member(id, group, root(seed))
            })
            .unwrap();
    };
    add(&mut world, 6);
    add(&mut world, BEN);
    world
        .devices
        .run(PHONE, |id| ClientCommand::rename_group(id, group, "Hikers"))
        .unwrap();
    world.settle();
    world.slow.clear();
    world.settle();
    assert_eq!(world.members(PHONE, group), [PHONE, 6]);
    let refused = world.devices.events(PHONE).into_iter().filter_map(|event| {
        let Body::GroupInviteeNotAdded(refused) = event else {
            return None;
        };
        Some(refused.invitee_identity)
    });
    assert_eq!(refused.collect::<Vec<_>>(), [root(BEN).to_vec()]);
}

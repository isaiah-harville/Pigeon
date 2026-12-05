// SPDX-License-Identifier: MPL-2.0

//! Group reactions: a member sets or removes one, and every other member
//! receives the same `GroupReactionReceived` the sender sees locally.

mod common;

use common::fixtures::{ThreeMemberGroup, three_member_group};
use common::{TestClient, TestIdentity, TestStore, event, outbound_of};
use pigeon_core::{ClientCommand, ClientOutput, Error, GroupId, wire_proto};

type Client = TestClient<TestStore>;

fn sent_text(client: &mut Client, command_id: &str, group_id: GroupId) -> (String, Vec<u8>) {
    let sent = client
        .execute(
            ClientCommand::send_group_text(command_id, group_id, b"hello".to_vec(), "").unwrap(),
        )
        .unwrap();
    let wire_proto::app_event::Body::GroupMessageReceived(local) = event(&sent, 0).body.unwrap()
    else {
        panic!("expected the sender's own GroupMessageReceived");
    };
    let payload = outbound_of(&sent, wire_proto::OutboundKind::GroupMessage).payload;
    (local.message_id, payload)
}

fn react(
    client: &mut Client,
    command_id: &str,
    group_id: GroupId,
    target: &str,
    reaction: Option<&str>,
) -> Result<ClientOutput, Error> {
    client.execute(ClientCommand::send_group_reaction(
        command_id, group_id, target, reaction,
    )?)
}

fn reactions(output: &ClientOutput) -> Vec<wire_proto::GroupReactionReceived> {
    (0..output.events.len())
        .filter_map(|index| match event(output, index).body? {
            wire_proto::app_event::Body::GroupReactionReceived(reaction) => Some(reaction),
            _ => None,
        })
        .collect()
}

fn deliver(client: &mut Client, command_id: &str, sent: &ClientOutput) -> ClientOutput {
    let payload = outbound_of(sent, wire_proto::OutboundKind::GroupMessage).payload;
    client
        .execute(ClientCommand::apply_group_message(command_id, payload).unwrap())
        .unwrap()
}

#[test]
fn a_members_reaction_reaches_the_other_members_and_echoes_locally() {
    let ThreeMemberGroup {
        mut owner,
        mut bob,
        mut carol,
        group_id,
        ..
    } = three_member_group();
    let (target, text) = sent_text(&mut owner, "owner-text", group_id);
    bob.execute(ClientCommand::apply_group_message("bob-text", text).unwrap())
        .unwrap();
    let bob_identity = TestIdentity::new(22).root_public().to_vec();

    let sent = react(&mut bob, "bob-like", group_id, &target, Some("👍")).unwrap();

    let local = reactions(&sent);
    assert_eq!(local.len(), 1, "the sender sees its own reaction");
    assert_eq!(local[0].sender_identity, bob_identity);
    assert_eq!(local[0].target_message_id, target);
    assert_eq!(local[0].reaction, "👍");
    for (client, id) in [(&mut owner, "owner-like"), (&mut carol, "carol-like")] {
        let received = reactions(&deliver(client, id, &sent));
        assert_eq!(received.len(), 1);
        assert_eq!(received[0].group_id, group_id.as_bytes().to_vec());
        assert_eq!(received[0].sender_identity, bob_identity);
        assert_eq!(received[0].target_message_id, target);
        assert_eq!(received[0].reaction, "👍");
        assert_eq!(received[0].message_id, local[0].message_id);
    }
}

#[test]
fn removing_a_reaction_reaches_the_other_members_as_an_empty_reaction() {
    let ThreeMemberGroup {
        mut owner,
        mut bob,
        group_id,
        ..
    } = three_member_group();
    let (target, _) = sent_text(&mut owner, "owner-text", group_id);
    let liked = react(&mut bob, "bob-like", group_id, &target, Some("❤️")).unwrap();
    assert_eq!(
        reactions(&deliver(&mut owner, "owner-like", &liked))[0].reaction,
        "❤️"
    );

    let removed = react(&mut bob, "bob-unlike", group_id, &target, None).unwrap();

    assert_eq!(reactions(&removed)[0].reaction, "");
    let received = reactions(&deliver(&mut owner, "owner-unlike", &removed));
    assert_eq!(received.len(), 1);
    assert_eq!(received[0].target_message_id, target);
    assert_eq!(received[0].reaction, "");
}

#[test]
fn a_reaction_over_128_bytes_is_refused() {
    let ThreeMemberGroup {
        mut owner,
        mut bob,
        group_id,
        ..
    } = three_member_group();
    let (target, _) = sent_text(&mut owner, "owner-text", group_id);
    let generation = bob.checkpoint_generation();

    let longest = "a".repeat(128);
    assert!(react(&mut bob, "bob-longest", group_id, &target, Some(&longest)).is_ok());
    let too_long = "a".repeat(129);
    assert!(matches!(
        react(&mut bob, "bob-too-long", group_id, &target, Some(&too_long)),
        Err(Error::ResourceLimit(_))
    ));
    assert_eq!(bob.checkpoint_generation(), generation + 1);
}

#[test]
fn a_reaction_must_name_a_group_message_id() {
    let ThreeMemberGroup {
        mut bob, group_id, ..
    } = three_member_group();
    let generation = bob.checkpoint_generation();

    for (index, target) in ["", "not-a-message-id", &"g".repeat(32), &"a".repeat(31)]
        .into_iter()
        .enumerate()
    {
        assert!(
            matches!(
                react(
                    &mut bob,
                    &format!("bad-{index}"),
                    group_id,
                    target,
                    Some("👍")
                ),
                Err(Error::MalformedBundle)
            ),
            "target {target:?} is refused"
        );
    }
    assert_eq!(bob.checkpoint_generation(), generation);
}

#[test]
fn a_reaction_in_an_unknown_group_is_refused() {
    let ThreeMemberGroup { mut bob, .. } = three_member_group();
    let target = "0".repeat(32);

    assert!(
        react(
            &mut bob,
            "stranger",
            GroupId::from_bytes([9; 32]),
            &target,
            Some("👍")
        )
        .is_err()
    );
}

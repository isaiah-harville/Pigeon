//! Messages for an epoch a member has not reached: their senders are unknown,
//! so whatever arrives, the group's ordered log keeps moving.

mod common;

use common::fixtures::*;
use common::*;
use pigeon_core::{ClientCommand, GroupMessageOutcome, wire_proto};
use prost::Message;

fn future_entry(real: &[u8], index: u32, bytes: usize) -> Vec<u8> {
    let mut entry = wire_proto::GroupApplicationCiphertext::decode(real).unwrap();
    entry.epoch += 8;
    entry.ciphertext = vec![0; bytes];
    entry.ciphertext[..4].copy_from_slice(&index.to_be_bytes());
    entry.encode_to_vec()
}

fn outcomes(bytes: usize, count: u32) -> Vec<GroupMessageOutcome> {
    let mut group = three_member_group();
    let real = group_text(&mut group.carol, "real", group.group_id);
    let outcomes = (0..count)
        .map(|index| {
            let entry = future_entry(&real, index, bytes);
            group
                .bob
                .execute(
                    ClientCommand::apply_group_message(format!("future-{index}"), entry).unwrap(),
                )
                .unwrap()
                .group_message_outcome
        })
        .collect();
    let after = group
        .bob
        .execute(ClientCommand::apply_group_message("after", real).unwrap())
        .unwrap();
    assert_eq!(after.events.len(), 1, "the entry behind them is delivered");
    assert_eq!(
        snapshot(&group.bob)
            .pending_outbound
            .iter()
            .filter(|item| item.kind == wire_proto::OutboundKind::GroupCoordinator as i32)
            .count(),
        1,
        "the missing epochs are asked for once"
    );
    outcomes
}

#[test]
fn entries_past_the_groups_buffer_are_passed_over() {
    use GroupMessageOutcome::{Accepted, Rejected};
    let outcomes = outcomes(4, 70);

    assert_eq!(outcomes[..64], [Accepted; 64]);
    assert_eq!(outcomes[64..], [Rejected; 6]);
}

#[test]
fn large_entries_past_the_groups_buffer_are_passed_over() {
    use GroupMessageOutcome::{Accepted, Rejected};
    let outcomes = outcomes(900 * 1024, 3);

    assert_eq!(outcomes, [Accepted, Accepted, Rejected]);
}

#[test]
fn a_full_buffer_in_one_group_leaves_room_in_another() {
    let mut group = three_member_group();
    let real = group_text(&mut group.carol, "real", group.group_id);
    let mut state = checkpoint(&group.bob);
    state.buffered_group_messages = (0..64)
        .map(|index: u32| wire_proto::BufferedGroupMessage {
            group_id: vec![9; 32],
            epoch: 40,
            message_id: vec![0; 16],
            ciphertext: index.to_be_bytes().to_vec(),
        })
        .collect();
    let mut bob = TestClient::new(
        TestStore::from_checkpoint(sealed(&state)),
        TestIdentity::new(22),
    )
    .unwrap();

    let entry = future_entry(&real, 1, 4);
    let applied = bob
        .execute(ClientCommand::apply_group_message("future", entry).unwrap())
        .unwrap();

    assert_eq!(applied.group_message_outcome, GroupMessageOutcome::Accepted);
    assert_eq!(checkpoint(&bob).buffered_group_messages.len(), 65);
}

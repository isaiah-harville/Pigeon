//! A client never saves a checkpoint it cannot load, and one that is full can
//! still acknowledge, shrink, and pick up where it stopped.

mod common;

use common::chat::*;
use common::fixtures::*;
use common::*;
use pigeon_core::{
    ClientCommand, Error, GroupMessageOutcome, MAX_CLIENT_CHECKPOINT_BYTES,
    MAX_PENDING_OUTBOUND_ENTRIES, StateStore, wire_proto,
};

fn stored_contact(index: u32) -> wire_proto::StoredPairwiseContact {
    let mut member_id = vec![0; 48];
    member_id[..4].copy_from_slice(&index.to_be_bytes());
    wire_proto::StoredPairwiseContact {
        member_id,
        mailbox_address: vec![7; 32],
        relay_url: RELAY.into(),
        relationship: wire_proto::PairwiseRelationship::Contact as i32,
        ..Default::default()
    }
}

fn state_with(contacts: Vec<wire_proto::StoredPairwiseContact>) -> wire_proto::ClientCheckpoint {
    wire_proto::ClientCheckpoint {
        version: 3,
        generation: 1,
        pairwise_contacts: contacts,
        ..Default::default()
    }
}

fn launch(state: &wire_proto::ClientCheckpoint) -> TestClient<TestStore> {
    TestClient::new(
        TestStore::from_checkpoint(sealed(state)),
        TestIdentity::new(1),
    )
    .unwrap()
}

fn relaunch(client: &TestClient<TestStore>) -> TestClient<TestStore> {
    let saved = client.store().load().unwrap().unwrap();
    TestClient::new(TestStore::from_checkpoint(saved), TestIdentity::new(1)).unwrap()
}

fn add_bob(client: &mut TestClient<TestStore>) -> Result<pigeon_core::ClientOutput, Error> {
    let bob = common::chat::client(2);
    client
        .execute(ClientCommand::register_pairwise_contact("add", card(&bob, "Bob"), RELAY).unwrap())
}

fn remove_contact(client: &mut TestClient<TestStore>, index: u32) {
    let member = pigeon_core::MemberId::from_bytes(&stored_contact(index).member_id).unwrap();
    client
        .execute(ClientCommand::remove_pairwise_contact(format!("remove-{index}"), member).unwrap())
        .unwrap();
}

#[test]
fn a_contact_past_the_limit_is_refused_before_it_is_saved() {
    let mut client = launch(&state_with((0..1024).map(stored_contact).collect()));

    let refused = add_bob(&mut client);

    assert!(matches!(refused, Err(Error::ClientFull("contacts"))));
    let mut client = relaunch(&client);
    remove_contact(&mut client, 0);
    add_bob(&mut client).unwrap();
    assert_eq!(snapshot(&relaunch(&client)).pairwise_contacts.len(), 1024);
}

#[test]
fn a_client_saved_past_a_limit_opens_and_can_shrink() {
    let mut client = launch(&state_with((0..1030).map(stored_contact).collect()));

    assert!(matches!(
        add_bob(&mut client),
        Err(Error::ClientFull("contacts"))
    ));
    for index in 0..7 {
        remove_contact(&mut client, index);
    }

    add_bob(&mut client).unwrap();
    assert_eq!(snapshot(&relaunch(&client)).pairwise_contacts.len(), 1024);
}

#[test]
fn a_checkpoint_past_the_size_limit_is_refused_before_it_is_saved_and_can_shrink() {
    let mut large = stored_contact(1);
    large.pending_key_package_ref = Vec::new();
    large.queued = vec![wire_proto::QueuedPairwisePayload {
        item_id: "queued".into(),
        payload: vec![0; MAX_CLIENT_CHECKPOINT_BYTES - 2000],
        local_only: false,
    }];
    let mut client = launch(&state_with(vec![large]));

    let refused = add_bob(&mut client);

    assert!(matches!(refused, Err(Error::ClientFull("stored bytes"))));
    let mut client = relaunch(&client);
    remove_contact(&mut client, 1);
    add_bob(&mut client).unwrap();
}

fn with_full_event_queue(client: &TestClient<TestStore>) -> TestClient<TestStore> {
    let mut state = checkpoint(client);
    state.pending_events = (0..MAX_PENDING_OUTBOUND_ENTRIES)
        .map(|index| wire_proto::AppEvent {
            version: pigeon_core::PROTOCOL_VERSION,
            event_id: format!("waiting-{index}"),
            body: Some(wire_proto::app_event::Body::GroupTypingChanged(
                Default::default(),
            )),
        })
        .collect();
    TestClient::new(
        TestStore::from_checkpoint(sealed(&state)),
        TestIdentity::new(22),
    )
    .unwrap()
}

#[test]
fn a_message_refused_by_a_full_client_arrives_once_the_host_acknowledges() {
    let ThreeMemberGroup {
        mut owner,
        bob,
        group_id,
        ..
    } = three_member_group();
    let message = group_text(&mut owner, "hello", group_id);
    let mut bob = with_full_event_queue(&bob);
    let apply = || ClientCommand::apply_group_message("in", message.clone()).unwrap();

    let refused = bob.execute(apply()).unwrap_err();

    assert!(matches!(refused, Error::ClientFull(_)), "{refused:?}");
    assert!(refused.may_clear());
    bob.execute(
        ClientCommand::acknowledge_effects("ack", Vec::new(), vec!["waiting-0".into()]).unwrap(),
    )
    .unwrap();
    let accepted = bob.execute(apply()).unwrap();
    assert_eq!(accepted.events.len(), 1);
    assert_eq!(
        accepted.group_message_outcome,
        GroupMessageOutcome::Accepted
    );
}

#[test]
fn a_full_client_can_acknowledge_and_leave_a_group() {
    let ThreeMemberGroup { bob, group_id, .. } = three_member_group();
    let mut state = checkpoint(&bob);
    state.pending_outbound = (0..MAX_PENDING_OUTBOUND_ENTRIES)
        .map(|index| wire_proto::OutboundItem {
            item_id: format!("waiting-{index}"),
            kind: wire_proto::OutboundKind::GroupMessage as i32,
            ..Default::default()
        })
        .collect();
    let mut bob = TestClient::new(
        TestStore::from_checkpoint(sealed(&state)),
        TestIdentity::new(22),
    )
    .unwrap();

    assert!(matches!(
        bob.execute(ClientCommand::send_group_text("text", group_id, b"hi".to_vec(), "").unwrap()),
        Err(Error::ClientFull(_))
    ));
    bob.execute(ClientCommand::leave_group("leave", group_id).unwrap())
        .unwrap();
    bob.execute(
        ClientCommand::acknowledge_effects("ack", vec!["waiting-0".into()], Vec::new()).unwrap(),
    )
    .unwrap();

    assert_eq!(
        snapshot(&bob).pending_outbound.len(),
        MAX_PENDING_OUTBOUND_ENTRIES
    );
    assert!(snapshot(&bob).groups[0].local_leave_pending);
}

#[test]
fn a_full_client_drops_a_delivery_receipt_so_the_host_can_settle_its_event() {
    let (mut alice, mut bob) = chatting();
    let sent = text(&mut alice, "text", member(2), "hi");
    apply(&mut bob, "in", &envelopes(&sent)[0]).unwrap();
    let event_id = snapshot(&bob).pending_events[0].event_id.clone();
    let mut state = checkpoint(&bob);
    state.pending_outbound = (0..MAX_PENDING_OUTBOUND_ENTRIES)
        .map(|index| wire_proto::OutboundItem {
            item_id: format!("waiting-{index}"),
            kind: wire_proto::OutboundKind::GroupMessage as i32,
            ..Default::default()
        })
        .collect();
    let mut bob = launched(state, 2);

    let receipt = bob
        .execute(ClientCommand::send_direct_acknowledgement("receipt", member(1), "text").unwrap())
        .unwrap();
    bob.execute(ClientCommand::acknowledge_effects("ack", Vec::new(), vec![event_id]).unwrap())
        .unwrap();

    assert!(receipt.outbound.is_empty());
    assert!(snapshot(&bob).pending_events.is_empty());
}

#[test]
fn an_effect_is_acknowledged_even_under_a_command_id_used_before() {
    let ThreeMemberGroup { bob, .. } = three_member_group();
    let mut bob = with_full_event_queue(&bob);
    let ack = |event: &str| {
        ClientCommand::acknowledge_effects("same-id", Vec::new(), vec![event.into()]).unwrap()
    };
    bob.execute(ack("waiting-0")).unwrap();

    bob.execute(ack("waiting-1")).unwrap();

    let waiting = snapshot(&bob).pending_events;
    assert_eq!(waiting.len(), MAX_PENDING_OUTBOUND_ENTRIES - 2);
    assert_eq!(waiting[0].event_id, "waiting-2");
}

fn ask_to_join(bob: &mut Client, command_id: &str) -> Vec<u8> {
    let asked = bob
        .execute(
            ClientCommand::create_group(
                command_id,
                command_id,
                vec![TestIdentity::new(1).root_public()],
                RELAY,
                TestIdentity::new(COORDINATOR).root_public(),
                false,
            )
            .unwrap(),
        )
        .unwrap();
    envelopes(&asked).remove(0)
}

#[test]
fn a_contact_who_keeps_asking_does_not_fill_the_client() {
    let (mut alice, mut bob) = chatting();
    let mut refused = None;
    for index in 0..40 {
        let request = ask_to_join(&mut bob, &format!("group-{index}"));
        if let Err(error) = apply(&mut alice, &format!("in-{index}"), &request) {
            refused = Some(error);
        }
    }

    let refused = refused.expect("the requests past the share are refused");
    assert!(!refused.may_clear(), "{refused:?}");
    assert_eq!(snapshot(&alice).pending_outbound.len(), 32);
    assert_chat_works(&mut alice, &mut bob, "after");
}

#[test]
fn asking_again_for_one_group_replaces_the_stored_key_package() {
    use pigeon_core::{GroupId, GroupJoinMaterial, TransactionalOpenMlsStorage};
    let [member, owner] = [1, 2].map(TestIdentity::new);
    let mut storage = TransactionalOpenMlsStorage::new();
    let mut issue = |group: u8| {
        GroupJoinMaterial::issue(
            &member,
            owner.root_public(),
            GroupId::from_bytes([group; 32]),
            [group; 32],
            &mut storage,
        )
        .unwrap();
        storage.export_checkpoint().unwrap().len()
    };
    issue(1);
    let full = (0..3).map(|_| issue(2)).last().map(|_| issue(2)).unwrap();

    for _ in 0..8 {
        let after = issue(2);
        assert!(after.abs_diff(full) < 2_000, "{after} is not near {full}");
    }
    assert!(issue(3) > full + 10_000, "another group's request is kept");
}

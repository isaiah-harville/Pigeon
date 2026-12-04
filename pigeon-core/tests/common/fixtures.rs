use pigeon_core::{
    ClientCommand, ClientOutput, ContactCard, GroupId, MemoryStateStore, SigningPublicKey,
    StateStore, wire_proto,
};

use super::{
    COORDINATOR, TestClient, TestIdentity, TestStore, apply_candidate, created_group_id,
    decode_outbound, outbound, outbound_of, receipt_hash, sequence_submission,
};

/// The contact card `identity` would show as a QR code.
pub fn contact_card(identity: &TestIdentity) -> Vec<u8> {
    ContactCard::new(
        &identity.root_public(),
        "Test",
        vec!["https://relay.example".to_owned()],
    )
    .unwrap()
    .encode()
}

/// Delivers every item to `recipient` and returns what it sent in reply.
pub fn deliver<S: StateStore>(
    recipient: &mut TestClient<S>,
    label: &str,
    items: &[pigeon_core::OutboundItem],
) -> Vec<pigeon_core::OutboundItem> {
    items
        .iter()
        .enumerate()
        .flat_map(|(index, item)| {
            receive_pairwise_control(recipient, &format!("{label}-{index}"), item).outbound
        })
        .collect()
}

/// Both sides add each other from their cards and exchange KeyPackages and
/// the Welcome until the chat exists on both.
pub fn register_pairwise_peers<S: StateStore>(
    left: &mut TestClient<S>,
    right: &mut TestClient<S>,
    label: &str,
) {
    let left_card = left
        .contact_card("Test", vec!["https://relay.example".to_owned()])
        .unwrap();
    let right_card = right
        .contact_card("Test", vec!["https://relay.example".to_owned()])
        .unwrap();
    let left_sent = left
        .execute(
            ClientCommand::register_pairwise_contact(
                format!("{label}-register-right"),
                right_card,
                "https://relay.example",
            )
            .unwrap(),
        )
        .unwrap()
        .outbound;
    let right_sent = right
        .execute(
            ClientCommand::register_pairwise_contact(
                format!("{label}-register-left"),
                left_card,
                "https://relay.example",
            )
            .unwrap(),
        )
        .unwrap()
        .outbound;
    let to_left = deliver(right, &format!("{label}-right-in"), &left_sent);
    let to_right = deliver(left, &format!("{label}-left-in"), &right_sent);
    assert!(deliver(left, &format!("{label}-left-welcome"), &to_left).is_empty());
    assert!(deliver(right, &format!("{label}-right-welcome"), &to_right).is_empty());
    acknowledge_all(left, &format!("{label}-left-ack"));
    acknowledge_all(right, &format!("{label}-right-ack"));
}

pub fn receive_pairwise_control<S: StateStore>(
    recipient: &mut TestClient<S>,
    command_id: &str,
    item: &pigeon_core::OutboundItem,
) -> ClientOutput {
    let payload = decode_outbound(item).payload;
    recipient
        .execute(ClientCommand::apply_pairwise_control(command_id, payload).unwrap())
        .unwrap()
}

/// The "Friends" group command that `group_clients` peers 1, 2, and 3 are set up for.
pub fn create_group() -> ClientCommand {
    ClientCommand::create_group(
        "command-1",
        "Friends",
        vec![
            TestIdentity::new(2).root_public(),
            TestIdentity::new(3).root_public(),
        ],
        "https://relay.example",
        TestIdentity::new(COORDINATOR).root_public(),
        false,
    )
    .unwrap()
}

/// An owner and two members with registered pairwise sessions to the owner.
pub fn group_clients<S: StateStore + Default>(
    owner_store: S,
    seeds: [u8; 3],
) -> [TestClient<S>; 3] {
    let [owner_seed, bob_seed, carol_seed] = seeds;
    let mut owner = TestClient::new(owner_store, TestIdentity::new(owner_seed)).unwrap();
    let mut bob = TestClient::new(S::default(), TestIdentity::new(bob_seed)).unwrap();
    let mut carol = TestClient::new(S::default(), TestIdentity::new(carol_seed)).unwrap();
    register_pairwise_peers(&mut owner, &mut bob, &format!("peer-{bob_seed}"));
    register_pairwise_peers(&mut owner, &mut carol, &format!("peer-{carol_seed}"));
    [owner, bob, carol]
}

pub struct CreatedGroup<S> {
    pub owner: TestClient<S>,
    pub bob: TestClient<S>,
    pub carol: TestClient<S>,
    pub created: ClientOutput,
}

/// Runs group creation through join material until the owner's MLS group exists.
/// The members have not yet applied their Welcomes.
pub fn create_group_with_members<S: StateStore + Default>(
    owner_store: S,
    seeds: [u8; 3],
    command_id: &str,
    name: &str,
    coordinator: SigningPublicKey,
    mesh_enabled: bool,
) -> CreatedGroup<S> {
    let [mut owner, mut bob, mut carol] = group_clients(owner_store, seeds);
    let pending = owner
        .execute(
            ClientCommand::create_group(
                command_id,
                name,
                vec![
                    TestIdentity::new(seeds[1]).root_public(),
                    TestIdentity::new(seeds[2]).root_public(),
                ],
                "https://relay.example",
                coordinator,
                mesh_enabled,
            )
            .unwrap(),
        )
        .unwrap();
    let bob_material = receive_pairwise_control(
        &mut bob,
        &format!("{command_id}-bob-material"),
        &pending.outbound[0],
    );
    let carol_material = receive_pairwise_control(
        &mut carol,
        &format!("{command_id}-carol-material"),
        &pending.outbound[1],
    );
    receive_pairwise_control(
        &mut owner,
        &format!("{command_id}-apply-bob"),
        &bob_material.outbound[0],
    );
    let created = receive_pairwise_control(
        &mut owner,
        &format!("{command_id}-apply-carol"),
        &carol_material.outbound[0],
    );
    CreatedGroup {
        owner,
        bob,
        carol,
        created,
    }
}

pub struct AnchoredGroup {
    pub owner: TestClient,
    pub group_id: GroupId,
    pub coordination_id: [u8; 32],
    pub receipt_head: [u8; 32],
    pub initial_candidate: Vec<u8>,
}

/// The "Friends" group of peers 1, 2, and 3 with its creation sequenced by the coordinator.
pub fn create_anchored_group() -> AnchoredGroup {
    let CreatedGroup {
        mut owner, created, ..
    } = create_group_with_members(
        MemoryStateStore::default(),
        [1, 2, 3],
        "command-1",
        "Friends",
        TestIdentity::new(COORDINATOR).root_public(),
        false,
    );
    let coordinator = outbound_of(&created, wire_proto::OutboundKind::GroupCoordinator);
    let coordination_id = coordinator.destination.as_slice().try_into().unwrap();
    let candidate = sequence_submission(&created, 1, [0; 32], coordination_id);
    apply_candidate(&mut owner, "anchor-receipt", candidate.clone());
    AnchoredGroup {
        owner,
        group_id: created_group_id(&created),
        coordination_id,
        receipt_head: receipt_hash(&candidate),
        initial_candidate: candidate,
    }
}

pub struct GroupWithDave {
    pub owner: TestClient,
    pub dave: TestClient,
    pub group_id: GroupId,
    pub coordination_id: [u8; 32],
    pub receipt_head: [u8; 32],
}

/// The anchored group after peer 4 (Dave) was added and has joined.
pub fn create_group_with_dave() -> GroupWithDave {
    let anchored = create_anchored_group();
    let mut owner = anchored.owner;
    let group_id = anchored.group_id;
    let coordination_id = anchored.coordination_id;
    let dave_identity = TestIdentity::new(4).root_public();
    let mut dave = TestClient::new(MemoryStateStore::default(), TestIdentity::new(4)).unwrap();
    register_pairwise_peers(&mut owner, &mut dave, "helper-dave");
    let invited = owner
        .execute(
            ClientCommand::add_group_member("helper-invite-dave", group_id, dave_identity).unwrap(),
        )
        .unwrap();
    let material =
        receive_pairwise_control(&mut dave, "helper-dave-material", &invited.outbound[0]);
    let staged = receive_pairwise_control(&mut owner, "helper-apply-dave", &material.outbound[0]);
    let canonical = sequence_submission(&staged, 2, anchored.receipt_head, coordination_id);
    let merged = apply_candidate(&mut owner, "helper-merge-dave", canonical.clone());
    let merged = outbound(&merged);
    let welcome = merged
        .iter()
        .find(|item| {
            item.kind == wire_proto::OutboundKind::Pairwise as i32
                && item.destination == pigeon_core::mailbox_address(&dave_identity)
        })
        .unwrap();
    let relay_control = merged
        .iter()
        .find(|item| item.kind == wire_proto::OutboundKind::GroupRelayControl as i32)
        .unwrap();
    owner
        .execute(
            ClientCommand::acknowledge_effects(
                "helper-ack-add-relay-control",
                vec![relay_control.item_id.clone()],
                Vec::new(),
            )
            .unwrap(),
        )
        .unwrap();
    dave.execute(
        ClientCommand::apply_pairwise_control("helper-join-dave", welcome.payload.clone()).unwrap(),
    )
    .unwrap();
    apply_candidate(
        &mut dave,
        "helper-anchor-initial",
        anchored.initial_candidate,
    );
    apply_candidate(&mut dave, "helper-anchor-add", canonical.clone());
    GroupWithDave {
        owner,
        dave,
        group_id,
        coordination_id,
        receipt_head: receipt_hash(&canonical),
    }
}

pub struct ThreeMemberGroup {
    pub owner: TestClient<TestStore>,
    pub bob: TestClient<TestStore>,
    pub carol: TestClient<TestStore>,
    pub group_id: GroupId,
    pub bob_store: TestStore,
}

/// Peers 21, 22, and 23 in one group bound to coordinator 61, with both Welcomes applied.
pub fn three_member_group() -> ThreeMemberGroup {
    let CreatedGroup {
        owner,
        mut bob,
        mut carol,
        created,
    } = create_group_with_members(
        TestStore::default(),
        [21, 22, 23],
        "create-receipts",
        "Receipt Birds",
        TestIdentity::new(61).root_public(),
        false,
    );
    let welcome_for = |member: SigningPublicKey| {
        outbound(&created)
            .into_iter()
            .find(|item| {
                item.kind == wire_proto::OutboundKind::Pairwise as i32
                    && item.destination == pigeon_core::mailbox_address(&member)
            })
            .unwrap()
            .payload
    };
    let bob_welcome = welcome_for(TestIdentity::new(22).root_public());
    let carol_welcome = welcome_for(TestIdentity::new(23).root_public());
    bob.execute(ClientCommand::apply_pairwise_control("welcome-bob", bob_welcome).unwrap())
        .unwrap();
    carol
        .execute(ClientCommand::apply_pairwise_control("welcome-carol", carol_welcome).unwrap())
        .unwrap();
    ThreeMemberGroup {
        owner,
        bob_store: bob.store().clone(),
        bob,
        carol,
        group_id: created_group_id(&created),
    }
}

pub fn group_text<S: StateStore>(
    client: &mut TestClient<S>,
    command_id: &str,
    group_id: GroupId,
) -> Vec<u8> {
    let sent = client
        .execute(
            ClientCommand::send_group_text(
                command_id,
                group_id,
                command_id.as_bytes().to_vec(),
                "",
            )
            .unwrap(),
        )
        .unwrap();
    outbound_of(&sent, wire_proto::OutboundKind::GroupMessage).payload
}

/// Acknowledges every pending outbound item and event, as a host does once
/// it has delivered them.
pub fn acknowledge_all<S: StateStore>(client: &mut TestClient<S>, command_id: &str) {
    let state = super::snapshot(client);
    client
        .execute(
            ClientCommand::acknowledge_effects(
                command_id,
                state
                    .pending_outbound
                    .into_iter()
                    .map(|item| item.item_id)
                    .collect(),
                state
                    .pending_events
                    .into_iter()
                    .map(|event| event.event_id)
                    .collect(),
            )
            .unwrap(),
        )
        .unwrap();
}

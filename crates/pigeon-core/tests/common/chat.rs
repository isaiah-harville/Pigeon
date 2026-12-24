//! Helpers for 1:1 chat tests: two clients, their cards, and the envelopes
//! that pass between them.

use pigeon_core::{
    ClientCommand, ClientOutput, Error, MemberId, MemoryStateStore, PigeonClient, WholeStateStore,
    wire_proto,
};
use prost::Message;

use super::fixtures::acknowledge_all;
use super::{TestIdentity, decode_outbound, snapshot};

pub type Client = PigeonClient<MemoryStateStore, TestIdentity>;
pub const RELAY: &str = "https://relay.example";

pub fn client(seed: u8) -> Client {
    Client::new(MemoryStateStore::default(), TestIdentity::new(seed)).unwrap()
}

/// A client that launches from `state`, as saved by the client with `seed`.
pub fn launched(state: wire_proto::ClientCheckpoint, seed: u8) -> Client {
    launched_as(state, TestIdentity::new(seed))
}

pub fn launched_as(mut state: wire_proto::ClientCheckpoint, identity: TestIdentity) -> Client {
    state.generation = 1;
    let mut store = MemoryStateStore::default();
    store.replace(0, super::sealed(&state)).unwrap();
    Client::new(store, identity).unwrap()
}

pub fn member(seed: u8) -> MemberId {
    MemberId::of(&TestIdentity::new(seed).root_public())
}

pub fn card(client: &Client, name: &str) -> Vec<u8> {
    client.contact_card(name, vec![RELAY.to_owned()]).unwrap()
}

pub fn envelopes(output: &ClientOutput) -> Vec<Vec<u8>> {
    output
        .outbound
        .iter()
        .map(decode_outbound)
        .filter(|item| item.kind == wire_proto::OutboundKind::Pairwise as i32)
        .map(|item| item.payload)
        .collect()
}

pub fn envelope(bytes: &[u8]) -> wire_proto::PairwiseEnvelope {
    wire_proto::PairwiseEnvelope::decode(bytes).unwrap()
}

pub fn is_key_package(bytes: &[u8]) -> bool {
    matches!(
        envelope(bytes).body,
        Some(wire_proto::pairwise_envelope::Body::KeyPackage(_))
    )
}

pub fn is_welcome(bytes: &[u8]) -> bool {
    matches!(
        envelope(bytes).body,
        Some(wire_proto::pairwise_envelope::Body::Welcome(_))
    )
}

/// The same envelope with an unknown field appended. Its bytes differ, so the
/// envelope-hash dedupe does not hide what the core does with a replay.
pub fn replayed(bytes: &[u8]) -> Vec<u8> {
    let mut bytes = bytes.to_vec();
    bytes.extend_from_slice(&[0xf8, 0x06, 0x01]);
    bytes
}

pub fn apply(client: &mut Client, id: &str, bytes: &[u8]) -> Result<ClientOutput, Error> {
    client.execute(ClientCommand::apply_pairwise_control(id, bytes.to_vec()).unwrap())
}

/// Applies each envelope in order and returns every envelope sent in reply.
pub fn pump(client: &mut Client, label: &str, envelopes_in: &[Vec<u8>]) -> Vec<Vec<u8>> {
    envelopes_in
        .iter()
        .enumerate()
        .flat_map(|(index, bytes)| {
            envelopes(&apply(client, &format!("{label}-{index}"), bytes).unwrap())
        })
        .collect()
}

pub fn register(
    client: &mut Client,
    id: &str,
    card: Vec<u8>,
    relationship: wire_proto::PairwiseRelationship,
) -> ClientOutput {
    client
        .execute(
            ClientCommand::register_pairwise_contact_with_relationship(
                id,
                card,
                RELAY,
                relationship,
            )
            .unwrap(),
        )
        .unwrap()
}

pub fn text(client: &mut Client, id: &str, to: MemberId, body: &str) -> ClientOutput {
    client
        .execute(ClientCommand::send_direct_text(id, to, body, "", 1).unwrap())
        .unwrap()
}

/// The text of every direct message event in `output`.
pub fn received_texts(output: &ClientOutput) -> Vec<String> {
    output
        .events
        .iter()
        .filter_map(|event| {
            let event = wire_proto::AppEvent::decode(event.encode().as_slice()).unwrap();
            let Some(wire_proto::app_event::Body::DirectApplicationReceived(received)) = event.body
            else {
                return None;
            };
            match received.application?.body? {
                wire_proto::direct_application::Body::Message(message) => Some(message.text),
                _ => None,
            }
        })
        .collect()
}

pub fn contact(client: &Client, member: MemberId) -> wire_proto::PairwiseContactState {
    snapshot(client)
        .pairwise_contacts
        .into_iter()
        .find(|contact| contact.member_id == member.as_bytes())
        .unwrap()
}

pub fn chat_id(client: &Client, member: MemberId) -> Vec<u8> {
    let state = super::checkpoint(client);
    state
        .pairwise_contacts
        .into_iter()
        .find(|contact| contact.member_id == member.as_bytes())
        .unwrap()
        .group_id
}

/// Alice (seed 1) and Bob (seed 2) with an established chat, both as
/// contacts, and no pending effects.
pub fn chatting() -> (Client, Client) {
    let mut alice = client(1);
    let mut bob = client(2);
    let to_bob = envelopes(&register(
        &mut alice,
        "alice-adds-bob",
        card(&bob, "Bob"),
        wire_proto::PairwiseRelationship::Contact,
    ));
    let to_alice = envelopes(&register(
        &mut bob,
        "bob-adds-alice",
        card(&alice, "Alice"),
        wire_proto::PairwiseRelationship::Contact,
    ));
    let replies_to_alice = pump(&mut bob, "bob-in", &to_bob);
    let replies_to_bob = pump(&mut alice, "alice-in", &to_alice);
    assert!(pump(&mut alice, "alice-welcome", &replies_to_alice).is_empty());
    assert!(pump(&mut bob, "bob-welcome", &replies_to_bob).is_empty());
    acknowledge_all(&mut alice, "alice-ack-setup");
    acknowledge_all(&mut bob, "bob-ack-setup");
    assert!(contact(&alice, member(2)).established);
    assert!(contact(&bob, member(1)).established);
    (alice, bob)
}

/// Sends one text each way and checks both arrive.
pub fn assert_chat_works(alice: &mut Client, bob: &mut Client, label: &str) {
    let sent = text(alice, &format!("{label}-a"), member(2), "ping");
    let received = apply(bob, &format!("{label}-b-in"), &envelopes(&sent)[0]).unwrap();
    assert_eq!(received_texts(&received), ["ping"]);
    let sent = text(bob, &format!("{label}-b"), member(1), "pong");
    let received = apply(alice, &format!("{label}-a-in"), &envelopes(&sent)[0]).unwrap();
    assert_eq!(received_texts(&received), ["pong"]);
}

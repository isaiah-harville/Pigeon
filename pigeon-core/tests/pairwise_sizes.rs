//! Sizes and in-process time of opening a 1:1 chat. Run with:
//! `cargo test --release -p pigeon-core --test pairwise_sizes -- --ignored --nocapture`

mod common;

use std::time::{Duration, Instant};

use common::chat::*;
use pigeon_core::{ClientCommand, wire_proto};

const RUNS: usize = 21;

#[test]
#[ignore = "measurement; run in release with --nocapture"]
fn report_pairwise_sizes_and_time_to_first_message() {
    let alice_card = client(1)
        .contact_card(
            "Alice Example",
            vec!["wss://relay.pigeonwire.app/ws".to_owned()],
        )
        .unwrap();
    println!("contact card: {} B", alice_card.len());

    let mut times = Vec::with_capacity(RUNS);
    let mut sizes = None;
    for run in 0..RUNS {
        let mut alice = client(1);
        let mut bob = client(2);
        let bob_card = card(&bob, "Bob");
        let started = Instant::now();
        let key_package = envelopes(&register(
            &mut alice,
            "add",
            bob_card,
            wire_proto::PairwiseRelationship::OutgoingRequest,
        ));
        alice
            .execute(
                ClientCommand::send_direct_message_request(
                    "hello",
                    member(2),
                    "Hello, here is my message",
                    1,
                    card(&alice, "Alice"),
                )
                .unwrap(),
            )
            .unwrap();
        let welcome = pump(&mut bob, "kp", &key_package);
        let first = pump(&mut alice, "welcome", &welcome);
        let read = apply(&mut bob, "first", &first[0]).unwrap();
        let elapsed = started.elapsed();
        assert_eq!(received_texts(&read).len(), 1);
        times.push(elapsed);
        if run == 0 {
            bob.execute(
                ClientCommand::set_pairwise_relationship(
                    "accept",
                    member(1),
                    wire_proto::PairwiseRelationship::Contact,
                )
                .unwrap(),
            )
            .unwrap();
            let steady = envelopes(&text(
                &mut bob,
                "steady",
                member(1),
                "twenty-one bytes text",
            ));
            sizes = Some((
                key_package[0].len(),
                welcome[0].len(),
                first[0].len(),
                steady[0].len(),
            ));
        }
    }
    let (key_package, welcome, first, steady) = sizes.unwrap();
    println!("KeyPackage envelope: {key_package} B");
    println!("Welcome envelope: {welcome} B");
    println!("first message (request with card): {first} B");
    println!("steady message, 21 B text: {steady} B");
    times.sort();
    println!(
        "time to first message, in process, {RUNS} runs: median {:?}, min {:?}, max {:?}",
        times[RUNS / 2],
        times[0],
        times[RUNS - 1]
    );
    assert!(times[RUNS / 2] < Duration::from_secs(5));
}

// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

use std::sync::atomic::AtomicBool;

use sha2::{Digest, Sha256};

use super::super::admission::{solve, transcript, AdmissionError};
use super::{capability, registration};

/// The corpus registration: coordination id `00..1f`, generation 3,
/// controller key `07`, one capability `06` with key `07` and every right.
fn corpus_registration() -> pigeon_core::wire_proto::GroupRelayRegistration {
    let mut registration = registration(0, vec![capability(7, 6)]);
    registration.coordination_id = (0..32).collect();
    registration
}

/// Fixed vectors for the challenge `0a` repeated 32 bytes, made by a separate
/// Python reimplementation of the relay's `verify_admission_solution` (first
/// counter, big-endian, whose hash has `difficulty` leading zero bits). The
/// relay's own test `the_client_admission_vector_passes_the_relay_verifier`
/// checks the 18-bit answer against the relay's verifier.
const VECTORS: [(u8, [u8; 8]); 3] = [
    (0, [0, 0, 0, 0, 0, 0, 0, 0]),
    (8, [0, 0, 0, 0, 0, 0, 0, 0xa0]),
    (18, [0, 0, 0, 0, 0, 0, 0x98, 0xa8]),
];

#[test]
fn the_transcript_matches_the_relay_layout() {
    let transcript = transcript(&corpus_registration()).unwrap();
    assert_eq!(
        hex::encode(Sha256::digest(&transcript)),
        "3b7f9583a3d3f25f07e739ce1b82ce9685bcab43e3a1437c02997d5e68a076e7"
    );
}

#[test]
fn the_solver_finds_the_relay_verified_answer_for_each_fixed_vector() {
    let transcript = transcript(&corpus_registration()).unwrap();
    for (difficulty, expected) in VECTORS {
        let solution = solve(
            &transcript,
            &[0x0a; 32],
            difficulty,
            &AtomicBool::new(false),
        );
        assert_eq!(solution, Ok(expected), "{difficulty} bits");
    }
}

#[test]
fn a_cancelled_solve_stops() {
    let transcript = transcript(&corpus_registration()).unwrap();
    assert_eq!(
        solve(&transcript, &[0x0a; 32], 32, &AtomicBool::new(true)),
        Err(AdmissionError::Cancelled)
    );
}

#[test]
fn a_registration_the_relay_would_refuse_has_no_transcript() {
    let mut short_id = corpus_registration();
    short_id.coordination_id.pop();
    let mut short_key = corpus_registration();
    short_key.capabilities[0].public_key.pop();
    let mut too_many = corpus_registration();
    too_many.capabilities = vec![capability(7, 6); 129];
    for registration in [short_id, short_key, too_many] {
        assert_eq!(transcript(&registration), Err(AdmissionError::Registration));
    }
}

/// The relay's default difficulty, solved for 20 different challenges in a
/// release build: `cargo test --release -p pigeon-client -- --ignored admission`.
#[test]
#[ignore = "a timing check; run it in a release build"]
fn admission_at_the_relays_default_18_bits_takes_under_a_second_at_the_median() {
    let transcript = transcript(&corpus_registration()).unwrap();
    let mut times: Vec<_> = (0..20u8)
        .map(|index| {
            let started = std::time::Instant::now();
            solve(&transcript, &[index; 32], 18, &AtomicBool::new(false)).unwrap();
            started.elapsed()
        })
        .collect();
    times.sort();
    let median = times[10];
    eprintln!(
        "admission at 18 bits: median {median:?}, slowest {:?}",
        times[19]
    );
    assert!(
        median < std::time::Duration::from_secs(1),
        "median {median:?}"
    );
}

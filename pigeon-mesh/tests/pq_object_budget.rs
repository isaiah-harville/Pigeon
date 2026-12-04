//! Post-quantum object sizes against the mesh limits.
//!
//! `cargo test --release -p pigeon-mesh --test pq_object_budget -- --ignored
//! --nocapture` prints fragment counts, reassembly heap, and a delivery-time
//! guess for each object.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use pigeon_mesh::limits::MAX_MESSAGE_BYTES;
use pigeon_mesh::{
    envelope, fragment, packet, Fragment, FragmentationError, Fragmenter, Reassembler,
};

struct Counting;

static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let live = LIVE.fetch_add(layout.size(), Ordering::SeqCst) + layout.size();
        PEAK.fetch_max(live, Ordering::SeqCst);
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        LIVE.fetch_sub(layout.size(), Ordering::SeqCst);
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// Bytes the mesh adds around a core object: packet and session envelope headers.
const FRAMING: usize = packet::HEADER_SIZE + envelope::HEADER_SIZE;

/// Core object sizes measured on suite 0x0051 (PQ-2, and the Welcome-by-size
/// run recorded in the plan's PQ-7 section).
const MESH_CAPABLE: [(&str, usize); 7] = [
    ("application message, 21 B text", 5_504),
    ("KeyPackage", 23_533),
    ("2-member Welcome", 46_371),
    ("2-member add commit", 49_529),
    ("32-member add commit", 92_860),
    ("128-member policy commit", 186_243),
    ("12-member Welcome", 248_019),
];

const RELAY_ONLY: [(&str, usize); 2] = [
    ("13-member Welcome", 268_311),
    ("128-member Welcome", 2_601_893),
];

/// Usable ATT value lengths: a 185 B MTU, a 247 B MTU, and iOS's largest.
const VALUE_LENGTHS: [usize; 3] = [182, 244, 512];
/// The app's per-fragment payload ceiling (`BluetoothConstants`).
const PAYLOAD_CEILING: usize = 503;

/// A guess, not a measurement: one write-with-response per 30 ms connection
/// interval on iOS.
const GUESSED_SECONDS_PER_FRAGMENT: f64 = 0.030;

fn payload_for(value_length: usize) -> usize {
    (value_length - fragment::HEADER_SIZE).min(PAYLOAD_CEILING)
}

fn mesh_message(core_bytes: usize) -> Vec<u8> {
    (0..core_bytes + FRAMING)
        .map(|i| (i * 31 % 251) as u8)
        .collect()
}

fn reassemble(wire: &[Vec<u8>]) -> Option<Vec<u8>> {
    let mut reassembler = Reassembler::default();
    let now = Instant::now();
    let mut result = None;
    for bytes in wire.iter().rev() {
        let fragment = Fragment::decode(bytes).unwrap();
        if let Some(done) = reassembler.ingest(0u8, fragment, now).unwrap() {
            result = Some(done);
        }
    }
    result
}

fn wire_fragments(message: &[u8], payload: usize) -> Vec<Vec<u8>> {
    Fragmenter::default()
        .fragment(message, payload)
        .unwrap()
        .iter()
        .map(Fragment::encode)
        .collect()
}

#[test]
fn every_mesh_capable_object_round_trips_at_a_182_byte_value_length() {
    for (name, core_bytes) in MESH_CAPABLE {
        let message = mesh_message(core_bytes);
        let wire = wire_fragments(&message, payload_for(182));
        assert!(wire.iter().all(|bytes| bytes.len() <= 182), "{name}");
        assert_eq!(reassemble(&wire).as_deref(), Some(&message[..]), "{name}");
    }
}

#[test]
fn relay_only_objects_are_refused_by_the_sender() {
    for (name, core_bytes) in RELAY_ONLY {
        assert_eq!(
            Fragmenter::default().fragment(&mesh_message(core_bytes), payload_for(182)),
            Err(FragmentationError::MessageTooLarge),
            "{name}"
        );
    }
}

#[test]
fn the_mesh_limit_separates_12_from_13_member_welcomes() {
    assert!(MESH_CAPABLE[6].1 + FRAMING <= MAX_MESSAGE_BYTES);
    assert!(RELAY_ONLY[0].1 + FRAMING > MAX_MESSAGE_BYTES);
}

#[test]
#[ignore = "measurement; run with --release -- --ignored --nocapture"]
fn print_mesh_budget_table() {
    println!(
        "{:<32} {:>10} {:>18} {:>18} {:>18} {:>12}",
        "object", "mesh B", "182 B: n / s", "244 B: n / s", "512 B: n / s", "heap @182"
    );
    for (name, core_bytes) in MESH_CAPABLE.iter().chain(RELAY_ONLY.iter()) {
        let message_bytes = core_bytes + FRAMING;
        let mut columns = Vec::new();
        for value_length in VALUE_LENGTHS {
            let count = message_bytes.div_ceil(payload_for(value_length));
            let seconds = count as f64 * GUESSED_SECONDS_PER_FRAGMENT;
            columns.push(format!("{count} / {seconds:.1}"));
        }
        let heap = if message_bytes <= MAX_MESSAGE_BYTES {
            let message = mesh_message(*core_bytes);
            let wire = wire_fragments(&message, payload_for(182));
            let baseline = LIVE.load(Ordering::SeqCst);
            PEAK.store(baseline, Ordering::SeqCst);
            let reassembled = reassemble(&wire).unwrap();
            assert_eq!(reassembled, message);
            (PEAK.load(Ordering::SeqCst) - baseline).to_string()
        } else {
            "refused".to_owned()
        };
        println!(
            "{name:<32} {message_bytes:>10} {:>18} {:>18} {:>18} {heap:>12}",
            columns[0], columns[1], columns[2]
        );
    }
}

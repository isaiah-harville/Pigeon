//! UniFFI surface for `pigeon-mesh` — the transport-agnostic mesh layer.
//!
//! Like the crypto surface in [`crate`], this is deliberately thin and
//! **byte-oriented**: the value types cross as plain records, the stateful
//! routers/(de)fragmenters cross as objects, and every payload is opaque bytes.
//! `pigeon-mesh` itself stays free of any UniFFI coupling; all the wire framing
//! and routing logic lives there, shared with non-Apple clients.

use std::sync::{Arc, Mutex};
use std::time::Instant;

use pigeon_mesh::{
    envelope as core_env, fragment as core_frag, limits, packet as core_pkt,
    reassembly as core_reassembly, EnvelopeType, Fragment, MeshPacket, Reception, SessionEnvelope,
};

/// Everything the mesh FFI can fail with, unifying the three `pigeon-mesh`
/// error enums. Decoding errors are surfaced (never papered over) so the host
/// drops malformed frames rather than acting on them.
#[derive(Debug, uniffi::Error)]
pub enum MeshError {
    /// A packet, fragment, or envelope byte encoding was malformed.
    Malformed,
    /// A fragment's index/count fields were inconsistent.
    Inconsistent,
    /// A message exceeded the mesh's size limit; send it by relay instead.
    TooLarge,
    /// A message needed more fragments than the wire format can address.
    TooManyFragments,
}

impl std::fmt::Display for MeshError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let s = match self {
            MeshError::Malformed => "malformed mesh framing",
            MeshError::Inconsistent => "inconsistent fragment",
            MeshError::TooLarge => "message too large for the mesh",
            MeshError::TooManyFragments => "message needs too many fragments",
        };
        f.write_str(s)
    }
}

impl std::error::Error for MeshError {}

impl From<core_pkt::MeshError> for MeshError {
    fn from(_: core_pkt::MeshError) -> Self {
        MeshError::Malformed
    }
}

impl From<core_env::EnvelopeError> for MeshError {
    fn from(_: core_env::EnvelopeError) -> Self {
        MeshError::Malformed
    }
}

impl From<core_frag::FragmentationError> for MeshError {
    fn from(e: core_frag::FragmentationError) -> Self {
        match e {
            core_frag::FragmentationError::MalformedFragment => MeshError::Malformed,
            core_frag::FragmentationError::InconsistentFragment => MeshError::Inconsistent,
            core_frag::FragmentationError::MessageTooLarge => MeshError::TooLarge,
            core_frag::FragmentationError::TooManyFragments => MeshError::TooManyFragments,
        }
    }
}

/// An end-to-end mesh packet (`version ‖ ttl ‖ packetID(16) ‖ payload`).
#[uniffi::remote(Record)]
pub struct MeshPacket {
    pub packet_id: Vec<u8>,
    pub ttl: u8,
    pub payload: Vec<u8>,
}

/// One BLE-sized piece of a logical message.
#[uniffi::remote(Record)]
pub struct Fragment {
    pub message_id: u16,
    pub index: u16,
    pub count: u16,
    pub payload: Vec<u8>,
}

/// What a [`SessionEnvelope`] carries.
#[uniffi::remote(Enum)]
pub enum EnvelopeType {
    Pairwise = 7,
    GroupMls = 8,
}

/// An addressed envelope routed inside a packet payload. Clients send it with
/// an all-zero `sender`.
#[uniffi::remote(Record)]
pub struct SessionEnvelope {
    pub kind: EnvelopeType,
    pub sender: Vec<u8>,
    pub recipient: Vec<u8>,
    pub payload: Vec<u8>,
}

/// The outcome of ingesting a packet: an optional payload to deliver locally and
/// an optional packet to rebroadcast.
#[uniffi::remote(Record)]
pub struct Reception {
    pub deliver: Option<Vec<u8>>,
    pub relay: Option<MeshPacket>,
}

/// The limits `pigeon-mesh` applies to fragmentation and reassembly, for hosts
/// that size their own buffers or fragments.
#[derive(uniffi::Record)]
pub struct MeshLimits {
    /// Bytes each fragment adds before its payload.
    pub fragment_header_bytes: u32,
    /// Largest message the fragmenter accepts or the reassembler completes.
    pub max_message_bytes: u32,
    /// Fragment payload bytes held for incomplete messages across every source.
    pub max_pending_bytes: u32,
    /// Milliseconds an incomplete message waits for its next fragment.
    pub partial_message_idle_timeout_ms: u32,
}

#[uniffi::export]
pub fn mesh_limits() -> MeshLimits {
    MeshLimits {
        fragment_header_bytes: core_frag::HEADER_SIZE as u32,
        max_message_bytes: limits::MAX_MESSAGE_BYTES as u32,
        max_pending_bytes: limits::MAX_PENDING_BYTES as u32,
        partial_message_idle_timeout_ms: limits::PARTIAL_MESSAGE_IDLE_TIMEOUT.as_millis() as u32,
    }
}

/// A fresh random 16-byte packet id.
#[uniffi::export]
pub fn mesh_packet_random_id() -> Vec<u8> {
    MeshPacket::random_id()
}

#[uniffi::export]
pub fn encode_mesh_packet(packet: MeshPacket) -> Vec<u8> {
    packet.encode()
}

#[uniffi::export]
pub fn decode_mesh_packet(data: Vec<u8>) -> Result<MeshPacket, MeshError> {
    Ok(MeshPacket::decode(&data)?)
}

/// The packet to relay (one fewer hop), or `None` at the hop limit.
#[uniffi::export]
pub fn relay_mesh_packet(packet: MeshPacket) -> Option<MeshPacket> {
    packet.relayed()
}

#[uniffi::export]
pub fn encode_fragment(fragment: Fragment) -> Vec<u8> {
    fragment.encode()
}

#[uniffi::export]
pub fn decode_fragment(data: Vec<u8>) -> Result<Fragment, MeshError> {
    Ok(Fragment::decode(&data)?)
}

#[uniffi::export]
pub fn encode_session_envelope(envelope: SessionEnvelope) -> Vec<u8> {
    envelope.encode()
}

#[uniffi::export]
pub fn decode_session_envelope(data: Vec<u8>) -> Result<SessionEnvelope, MeshError> {
    Ok(SessionEnvelope::decode(&data)?)
}

/// Flood-based mesh routing with duplicate suppression. Wraps the core router
/// behind a `Mutex` so the object's mutating operations are `&self` methods.
#[derive(uniffi::Object)]
pub struct MeshRouter {
    inner: Mutex<core_pkt::MeshRouter>,
}

#[uniffi::export]
impl MeshRouter {
    /// A router with the default hop limit (8) and seen-cache size (1024).
    #[uniffi::constructor]
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            inner: Mutex::new(core_pkt::MeshRouter::default()),
        })
    }

    /// Wraps `payload` in a fresh, self-suppressed packet for sending.
    pub fn originate(&self, payload: Vec<u8>) -> MeshPacket {
        self.inner
            .lock()
            .expect("mesh router poisoned")
            .originate(payload)
    }

    /// Processes an inbound packet; retryable duplicates deliver locally only.
    pub fn ingest(&self, packet: MeshPacket) -> Reception {
        self.inner
            .lock()
            .expect("mesh router poisoned")
            .ingest(packet)
    }

    /// Reports whether the local consumer needs redelivery before it can ack.
    pub fn set_delivery_retryable(&self, packet_id: Vec<u8>, retryable: bool) {
        self.inner
            .lock()
            .expect("mesh router poisoned")
            .set_delivery_retryable(&packet_id, retryable);
    }
}

/// Splits outbound messages into BLE-sized fragments with rolling message ids.
#[derive(uniffi::Object)]
pub struct Fragmenter {
    inner: Mutex<core_frag::Fragmenter>,
}

#[uniffi::export]
impl Fragmenter {
    #[uniffi::constructor]
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            inner: Mutex::new(core_frag::Fragmenter::default()),
        })
    }

    /// Fragments `message` into pieces of at most `max_payload_per_fragment`
    /// bytes. A zero size is rejected (rather than panicking across the FFI).
    pub fn fragment(
        &self,
        message: Vec<u8>,
        max_payload_per_fragment: u32,
    ) -> Result<Vec<Fragment>, MeshError> {
        if max_payload_per_fragment == 0 {
            return Err(MeshError::Inconsistent);
        }
        Ok(self
            .inner
            .lock()
            .expect("fragmenter poisoned")
            .fragment(&message, max_payload_per_fragment as usize)?)
    }
}

/// Reassembles fragments from every link into whole messages, within the
/// limits [`mesh_limits`] reports.
#[derive(uniffi::Object)]
pub struct Reassembler {
    inner: Mutex<core_reassembly::Reassembler<String>>,
}

#[uniffi::export]
impl Reassembler {
    #[uniffi::constructor]
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            inner: Mutex::new(core_reassembly::Reassembler::default()),
        })
    }

    /// Feeds one fragment from `source` in; returns the whole message once
    /// complete.
    pub fn ingest(&self, source: String, fragment: Fragment) -> Result<Option<Vec<u8>>, MeshError> {
        Ok(self.inner.lock().expect("reassembler poisoned").ingest(
            source,
            fragment,
            Instant::now(),
        )?)
    }

    /// Drops incomplete messages that have waited too long for a fragment.
    pub fn expire(&self) {
        self.inner
            .lock()
            .expect("reassembler poisoned")
            .expire(Instant::now());
    }

    /// Drops every incomplete message from `source`.
    pub fn drop_source(&self, source: String) {
        self.inner
            .lock()
            .expect("reassembler poisoned")
            .drop_source(&source);
    }

    pub fn pending_bytes(&self) -> u64 {
        self.inner
            .lock()
            .expect("reassembler poisoned")
            .pending_bytes() as u64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn core_owned_pairwise_envelope_round_trips_across_ffi() {
        let envelope = SessionEnvelope {
            kind: EnvelopeType::Pairwise,
            sender: vec![0x31; 32],
            recipient: vec![0x42; 32],
            payload: b"opaque core ciphertext".to_vec(),
        };

        let decoded = decode_session_envelope(encode_session_envelope(envelope)).unwrap();

        assert!(matches!(decoded.kind, EnvelopeType::Pairwise));
        assert_eq!(decoded.sender, vec![0x31; 32]);
        assert_eq!(decoded.recipient, vec![0x42; 32]);
        assert_eq!(decoded.payload, b"opaque core ciphertext");
    }

    #[test]
    fn core_owned_group_envelope_round_trips_across_ffi() {
        let envelope = SessionEnvelope {
            kind: EnvelopeType::GroupMls,
            sender: vec![0x51; 32],
            recipient: vec![0x62; 32],
            payload: b"opaque MLS ciphertext".to_vec(),
        };

        let decoded = decode_session_envelope(encode_session_envelope(envelope)).unwrap();

        assert!(matches!(decoded.kind, EnvelopeType::GroupMls));
        assert_eq!(decoded.sender, vec![0x51; 32]);
        assert_eq!(decoded.recipient, vec![0x62; 32]);
        assert_eq!(decoded.payload, b"opaque MLS ciphertext");
    }

    #[test]
    fn router_preserves_retryable_delivery_across_ffi() {
        let router = MeshRouter::new();
        let inbound = MeshPacket {
            packet_id: mesh_packet_random_id(),
            ttl: 3,
            payload: b"inbound".to_vec(),
        };
        let first = router.ingest(inbound.clone());
        assert_eq!(first.deliver.as_deref(), Some(&b"inbound"[..]));
        assert!(first.relay.is_some());

        router.set_delivery_retryable(inbound.packet_id.clone(), true);
        let retry = router.ingest(inbound.clone());
        assert_eq!(retry.deliver.as_deref(), Some(&b"inbound"[..]));
        assert!(retry.relay.is_none());

        router.set_delivery_retryable(inbound.packet_id.clone(), false);
        let consumed = router.ingest(inbound);
        assert!(consumed.deliver.is_none());
        assert!(consumed.relay.is_none());
    }

    #[test]
    fn fragmenter_refuses_a_message_over_the_reported_limit() {
        let limit = mesh_limits().max_message_bytes as usize;
        let fragmenter = Fragmenter::new();
        assert!(fragmenter.fragment(vec![0; limit], 175).is_ok());
        assert!(matches!(
            fragmenter.fragment(vec![0; limit + 1], 175),
            Err(MeshError::TooLarge)
        ));
    }

    #[test]
    fn reassembler_keeps_sources_apart_and_drops_one_on_request() {
        let reassembler = Reassembler::new();
        let first = Fragment {
            message_id: 1,
            index: 0,
            count: 2,
            payload: vec![1; 10],
        };
        reassembler.ingest("a".into(), first.clone()).unwrap();
        reassembler.ingest("b".into(), first).unwrap();
        assert_eq!(reassembler.pending_bytes(), 20);

        reassembler.drop_source("a".into());
        assert_eq!(reassembler.pending_bytes(), 10);
        let last = Fragment {
            message_id: 1,
            index: 1,
            count: 2,
            payload: vec![2],
        };
        assert_eq!(
            reassembler.ingest("b".into(), last).unwrap(),
            Some([vec![1; 10], vec![2]].concat())
        );
    }
}

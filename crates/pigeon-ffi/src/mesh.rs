//! UniFFI surface for `pigeon-mesh`, the framing around every 1:1 relay item.
//!
//! Like the crypto surface in [`crate`], this is deliberately thin and
//! **byte-oriented**: the value types cross as plain records and every payload
//! is opaque bytes. `pigeon-mesh` itself stays free of any UniFFI coupling.

use pigeon_mesh::{envelope as core_env, packet as core_pkt};
use pigeon_mesh::{EnvelopeType, MeshPacket, SessionEnvelope};

/// A packet or envelope byte encoding was malformed, so the host drops it.
#[derive(Debug, uniffi::Error)]
pub enum MeshError {
    Malformed,
}

impl std::fmt::Display for MeshError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("malformed mesh framing")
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

/// The packet around a relay item (`version ‖ ttl ‖ packetID(16) ‖ payload`).
#[uniffi::remote(Record)]
pub struct MeshPacket {
    pub packet_id: Vec<u8>,
    pub ttl: u8,
    pub payload: Vec<u8>,
}

/// What a [`SessionEnvelope`] carries.
#[uniffi::remote(Enum)]
pub enum EnvelopeType {
    Pairwise = 7,
    GroupMls = 8,
}

/// An addressed envelope inside a packet payload. Clients send it with an
/// all-zero `sender`.
#[uniffi::remote(Record)]
pub struct SessionEnvelope {
    pub kind: EnvelopeType,
    pub sender: Vec<u8>,
    pub recipient: Vec<u8>,
    pub payload: Vec<u8>,
}

/// Wraps `payload` for a relay, under a fresh random packet id.
#[uniffi::export]
pub fn relay_mesh_packet(payload: Vec<u8>) -> MeshPacket {
    MeshPacket::for_relay(payload)
}

#[uniffi::export]
pub fn encode_mesh_packet(packet: MeshPacket) -> Vec<u8> {
    packet.encode()
}

#[uniffi::export]
pub fn decode_mesh_packet(data: Vec<u8>) -> Result<MeshPacket, MeshError> {
    Ok(MeshPacket::decode(&data)?)
}

#[uniffi::export]
pub fn encode_session_envelope(envelope: SessionEnvelope) -> Vec<u8> {
    envelope.encode()
}

#[uniffi::export]
pub fn decode_session_envelope(data: Vec<u8>) -> Result<SessionEnvelope, MeshError> {
    Ok(SessionEnvelope::decode(&data)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wrapped_envelope_round_trips_across_ffi() {
        for kind in [EnvelopeType::Pairwise, EnvelopeType::GroupMls] {
            let envelope = SessionEnvelope {
                kind,
                sender: vec![0x31; 32],
                recipient: vec![0x42; 32],
                payload: b"opaque core ciphertext".to_vec(),
            };
            let packet = relay_mesh_packet(encode_session_envelope(envelope.clone()));

            let received = decode_mesh_packet(encode_mesh_packet(packet)).unwrap();

            assert_eq!(decode_session_envelope(received.payload).unwrap(), envelope);
        }
    }
}

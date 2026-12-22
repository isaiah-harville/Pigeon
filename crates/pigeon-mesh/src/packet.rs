//! The packet around the session envelope in every relay item.

/// Protocol version byte at the head of every packet.
pub const VERSION: u8 = 1;
/// Length of a packet id, in bytes.
pub const ID_SIZE: usize = 16;
/// Fixed header size: `version(1) ‖ ttl(1) ‖ packetID(16)`.
pub const HEADER_SIZE: usize = 18;
/// The hop count of a relay item. Released apps forward a packet with a higher
/// one to nearby devices.
pub const RELAY_TTL: u8 = 1;

/// A malformed packet could not be decoded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MeshError {
    /// The bytes were too short or carried an unknown version.
    MalformedPacket,
}

impl std::fmt::Display for MeshError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("malformed mesh packet")
    }
}

impl std::error::Error for MeshError {}

/// A packet. The `payload` is opaque ciphertext.
///
/// Wire layout (18-byte header): `version(1) ‖ ttl(1) ‖ packetID(16) ‖ payload`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MeshPacket {
    /// Fresh for each copy sent. Released apps drop a second packet with an id
    /// they have seen.
    pub packet_id: Vec<u8>,
    /// Remaining hops.
    pub ttl: u8,
    pub payload: Vec<u8>,
}

impl MeshPacket {
    /// Wraps `payload` for a relay, under a fresh random id. The id is unique,
    /// not secret.
    pub fn for_relay(payload: Vec<u8>) -> Self {
        let mut packet_id = vec![0u8; ID_SIZE];
        getrandom::getrandom(&mut packet_id).expect("OS entropy source failed");
        Self {
            packet_id,
            ttl: RELAY_TTL,
            payload,
        }
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(HEADER_SIZE + self.payload.len());
        out.push(VERSION);
        out.push(self.ttl);
        out.extend_from_slice(&self.packet_id);
        out.extend_from_slice(&self.payload);
        out
    }

    pub fn decode(data: &[u8]) -> Result<Self, MeshError> {
        if data.len() < HEADER_SIZE || data[0] != VERSION {
            return Err(MeshError::MalformedPacket);
        }
        Ok(Self {
            ttl: data[1],
            packet_id: data[2..18].to_vec(),
            payload: data[18..].to_vec(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packet_bytes_are_stable() {
        let packet = MeshPacket {
            packet_id: (0..16).collect(),
            ttl: 8,
            payload: b"carrier".to_vec(),
        };
        let bytes =
            b"\x01\x08\x00\x01\x02\x03\x04\x05\x06\x07\x08\x09\x0a\x0b\x0c\x0d\x0e\x0fcarrier";

        assert_eq!(packet.encode(), bytes);
        assert_eq!(MeshPacket::decode(bytes), Ok(packet));
    }

    #[test]
    fn a_relay_packet_has_one_hop_and_a_fresh_id() {
        let first = MeshPacket::for_relay(b"hi".to_vec());
        let second = MeshPacket::for_relay(b"hi".to_vec());

        assert_eq!(first.ttl, 1);
        assert_eq!(first.packet_id.len(), ID_SIZE);
        assert_ne!(first.packet_id, second.packet_id);
    }

    #[test]
    fn decode_rejects_short_or_bad_version() {
        assert_eq!(
            MeshPacket::decode(&[1, 2, 3]),
            Err(MeshError::MalformedPacket)
        );
        let mut bytes = MeshPacket::for_relay(b"hi".to_vec()).encode();
        bytes[0] = 0x09;
        assert_eq!(MeshPacket::decode(&bytes), Err(MeshError::MalformedPacket));
    }
}

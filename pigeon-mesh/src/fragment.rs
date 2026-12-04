//! Splits logical messages into BLE-sized fragments.
//!
//! Bluetooth LE delivers small payloads (the usable ATT MTU is often
//! ~180–500 bytes), so any message larger than one fragment is chopped up on
//! send. [`crate::reassembly`] stitches the pieces back together.

use crate::limits::MAX_MESSAGE_BYTES;

/// Fixed header size: `version(1) ‖ messageID(2) ‖ index(2) ‖ count(2)`.
pub const HEADER_SIZE: usize = 7;
/// Protocol version byte at the head of every fragment.
pub const VERSION: u8 = 1;

/// Why a fragment or message could not be processed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FragmentationError {
    /// A fragment's bytes were malformed or too short to decode.
    MalformedFragment,
    /// A fragment's index/count fields are inconsistent (e.g. index >= count).
    InconsistentFragment,
    /// The message exceeds [`MAX_MESSAGE_BYTES`], so it must travel by relay.
    MessageTooLarge,
    /// The message needs more fragments than the wire format can address.
    TooManyFragments,
}

impl std::fmt::Display for FragmentationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let s = match self {
            FragmentationError::MalformedFragment => "malformed fragment",
            FragmentationError::InconsistentFragment => "inconsistent fragment index/count",
            FragmentationError::MessageTooLarge => "message too large for the mesh",
            FragmentationError::TooManyFragments => "message needs too many fragments",
        };
        f.write_str(s)
    }
}

impl std::error::Error for FragmentationError {}

/// One BLE-sized piece of a logical message.
///
/// Wire layout (7-byte header, big-endian): `version(1) ‖ messageID(2) ‖
/// index(2) ‖ count(2) ‖ payload`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fragment {
    /// Identifies the logical message this fragment belongs to (per link,
    /// wraps at 2^16).
    pub message_id: u16,
    /// Zero-based position of this fragment within the message.
    pub index: u16,
    /// Total number of fragments in the message.
    pub count: u16,
    pub payload: Vec<u8>,
}

impl Fragment {
    pub fn new(message_id: u16, index: u16, count: u16, payload: Vec<u8>) -> Self {
        Self {
            message_id,
            index,
            count,
            payload,
        }
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(HEADER_SIZE + self.payload.len());
        out.push(VERSION);
        out.extend_from_slice(&self.message_id.to_be_bytes());
        out.extend_from_slice(&self.index.to_be_bytes());
        out.extend_from_slice(&self.count.to_be_bytes());
        out.extend_from_slice(&self.payload);
        out
    }

    pub fn decode(data: &[u8]) -> Result<Self, FragmentationError> {
        if data.len() < HEADER_SIZE || data[0] != VERSION {
            return Err(FragmentationError::MalformedFragment);
        }
        let message_id = u16::from_be_bytes([data[1], data[2]]);
        let index = u16::from_be_bytes([data[3], data[4]]);
        let count = u16::from_be_bytes([data[5], data[6]]);
        let payload = data[HEADER_SIZE..].to_vec();
        if count < 1 || index >= count {
            return Err(FragmentationError::InconsistentFragment);
        }
        Ok(Self {
            message_id,
            index,
            count,
            payload,
        })
    }
}

/// Splits outbound messages into ordered fragments, assigning each message a
/// rolling identifier so the peer can group its fragments.
pub struct Fragmenter {
    next_message_id: u16,
}

impl Default for Fragmenter {
    fn default() -> Self {
        Self::new(0)
    }
}

impl Fragmenter {
    pub fn new(initial_message_id: u16) -> Self {
        Self {
            next_message_id: initial_message_id,
        }
    }

    /// Fragments `message` so each fragment's payload is at most
    /// `max_payload_per_fragment` bytes (the negotiated usable MTU minus
    /// [`HEADER_SIZE`]). A message over [`MAX_MESSAGE_BYTES`] is refused with
    /// [`FragmentationError::MessageTooLarge`] before any fragment is made.
    pub fn fragment(
        &mut self,
        message: &[u8],
        max_payload_per_fragment: usize,
    ) -> Result<Vec<Fragment>, FragmentationError> {
        assert!(
            max_payload_per_fragment > 0,
            "fragment payload size must be positive"
        );
        if message.len() > MAX_MESSAGE_BYTES {
            return Err(FragmentationError::MessageTooLarge);
        }

        let id = self.next_message_id;
        self.next_message_id = self.next_message_id.wrapping_add(1);

        let chunk_count = message.len().div_ceil(max_payload_per_fragment).max(1);
        if chunk_count > u16::MAX as usize {
            return Err(FragmentationError::TooManyFragments);
        }

        let mut fragments = Vec::with_capacity(chunk_count);
        let mut offset = 0usize;
        for i in 0..chunk_count {
            let end = (offset + max_payload_per_fragment).min(message.len());
            fragments.push(Fragment {
                message_id: id,
                index: i as u16,
                count: chunk_count as u16,
                payload: message[offset..end].to_vec(),
            });
            offset = end;
        }
        Ok(fragments)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fragment_round_trip() {
        let fragment = Fragment::new(0xBEEF, 3, 10, vec![0x5A; 50]);
        let decoded = Fragment::decode(&fragment.encode()).unwrap();
        assert_eq!(decoded, fragment);
        assert_eq!(fragment.encode().len(), HEADER_SIZE + 50);
    }

    #[test]
    fn decode_rejects_short_data() {
        assert_eq!(
            Fragment::decode(&[1, 2, 3]),
            Err(FragmentationError::MalformedFragment)
        );
    }

    #[test]
    fn decode_rejects_bad_version() {
        let mut bytes = Fragment::new(1, 0, 1, Vec::new()).encode();
        bytes[0] = 0xFF;
        assert_eq!(
            Fragment::decode(&bytes),
            Err(FragmentationError::MalformedFragment)
        );
    }

    #[test]
    fn decode_rejects_index_beyond_count() {
        let bytes = vec![VERSION, 0x00, 0x01, 0x00, 0x05, 0x00, 0x03];
        assert_eq!(
            Fragment::decode(&bytes),
            Err(FragmentationError::InconsistentFragment)
        );
    }

    #[test]
    fn each_message_gets_distinct_id() {
        let mut fragmenter = Fragmenter::default();
        let first = fragmenter.fragment(&[1; 10], 100).unwrap()[0].message_id;
        let second = fragmenter.fragment(&[2; 10], 100).unwrap()[0].message_id;
        assert_ne!(first, second);
    }

    #[test]
    fn a_message_at_the_mesh_limit_is_fragmented() {
        let fragments = Fragmenter::default()
            .fragment(&vec![0; MAX_MESSAGE_BYTES], 175)
            .unwrap();
        assert_eq!(fragments.len(), MAX_MESSAGE_BYTES.div_ceil(175));
    }

    #[test]
    fn a_message_over_the_mesh_limit_is_refused_before_fragmenting() {
        let mut fragmenter = Fragmenter::new(9);
        assert_eq!(
            fragmenter.fragment(&vec![0; MAX_MESSAGE_BYTES + 1], 175),
            Err(FragmentationError::MessageTooLarge)
        );
        assert_eq!(fragmenter.fragment(&[1], 175).unwrap()[0].message_id, 9);
    }
}

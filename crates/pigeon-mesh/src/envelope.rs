//! The addressed envelope inside a packet's payload. It says which mailbox a
//! message is for and what kind of payload it carries. The payload is opaque.

/// Protocol version byte at the head of every envelope.
pub const VERSION: u8 = 1;
/// Length of the sender and recipient fields, in bytes.
pub const ID_SIZE: usize = 32;
/// The sender field every client writes. A relay sees the header in the
/// clear, so naming the sender there would tell it who wrote to whom. The field stays in the header so older clients still decode it.
pub const ANONYMOUS_SENDER: [u8; ID_SIZE] = [0; ID_SIZE];
/// Fixed header size: `version(1) ‖ type(1) ‖ sender(32) ‖ recipient(32)`.
pub const HEADER_SIZE: usize = 66;

/// A malformed envelope could not be decoded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EnvelopeError {
    /// The bytes were too short, the version unknown, or the type byte invalid.
    MalformedEnvelope,
}

impl std::fmt::Display for EnvelopeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("malformed session envelope")
    }
}

impl std::error::Error for EnvelopeError {}

/// What an envelope carries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum EnvelopeType {
    /// Opaque pairwise ciphertext produced and consumed by `pigeon-core`.
    /// Hosts may route it but never inspect or advance its ratchet.
    Pairwise = 7,
    /// Opaque MLS group ciphertext, addressed by group id. Older clients sent
    /// it over nearby links. No client sends it, and receivers ignore it.
    GroupMls = 8,
}

impl EnvelopeType {
    pub fn from_u8(value: u8) -> Option<Self> {
        match value {
            7 => Some(Self::Pairwise),
            8 => Some(Self::GroupMls),
            _ => None,
        }
    }

    pub fn as_u8(self) -> u8 {
        self as u8
    }
}

/// An addressed envelope. `recipient` is the 32-byte mailbox address (or, for
/// [`EnvelopeType::GroupMls`], group id) it is routed to; `payload` is opaque
/// ciphertext. `sender` is [`ANONYMOUS_SENDER`] on everything a client sends
/// ([`SessionEnvelope::anonymous`]); no receiver reads it.
///
/// Wire layout (66-byte header): `version(1) ‖ type(1) ‖ sender(32) ‖
/// recipient(32) ‖ payload`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionEnvelope {
    pub kind: EnvelopeType,
    pub sender: Vec<u8>,
    pub recipient: Vec<u8>,
    pub payload: Vec<u8>,
}

impl SessionEnvelope {
    pub fn new(kind: EnvelopeType, sender: Vec<u8>, recipient: Vec<u8>, payload: Vec<u8>) -> Self {
        Self {
            kind,
            sender,
            recipient,
            payload,
        }
    }

    /// An envelope with the [`ANONYMOUS_SENDER`], the only kind a client sends.
    pub fn anonymous(kind: EnvelopeType, recipient: Vec<u8>, payload: Vec<u8>) -> Self {
        Self::new(kind, ANONYMOUS_SENDER.to_vec(), recipient, payload)
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(HEADER_SIZE + self.payload.len());
        out.push(VERSION);
        out.push(self.kind.as_u8());
        out.extend_from_slice(&self.sender);
        out.extend_from_slice(&self.recipient);
        out.extend_from_slice(&self.payload);
        out
    }

    pub fn decode(data: &[u8]) -> Result<Self, EnvelopeError> {
        if data.len() < HEADER_SIZE || data[0] != VERSION {
            return Err(EnvelopeError::MalformedEnvelope);
        }
        let kind = EnvelopeType::from_u8(data[1]).ok_or(EnvelopeError::MalformedEnvelope)?;
        Ok(Self {
            kind,
            sender: data[2..34].to_vec(),
            recipient: data[34..66].to_vec(),
            payload: data[66..].to_vec(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(byte: u8) -> Vec<u8> {
        vec![byte; ID_SIZE]
    }

    #[test]
    fn every_envelope_type_round_trips() {
        for (kind, wire_byte) in [(EnvelopeType::Pairwise, 7), (EnvelopeType::GroupMls, 8)] {
            let env = SessionEnvelope::new(kind, id(0x31), id(0x42), b"opaque ciphertext".to_vec());
            let encoded = env.encode();

            assert_eq!(encoded[1], wire_byte);
            assert_eq!(SessionEnvelope::decode(&encoded).unwrap(), env);
        }
    }

    #[test]
    fn an_anonymous_envelope_writes_zeros_where_the_sender_was() {
        let env = SessionEnvelope::anonymous(EnvelopeType::Pairwise, id(0x42), b"c".to_vec());
        let encoded = env.encode();

        assert_eq!(encoded.len(), HEADER_SIZE + 1);
        assert_eq!(encoded[2..2 + ID_SIZE], [0; ID_SIZE]);
        assert_eq!(encoded[2 + ID_SIZE..HEADER_SIZE], id(0x42)[..]);
        assert_eq!(SessionEnvelope::decode(&encoded).unwrap(), env);
    }

    #[test]
    fn envelope_bytes_are_stable() {
        let bytes = [&[1, 7][..], &[0; 32], &[0x42; 32], b"opaque ciphertext"].concat();
        let env = SessionEnvelope::anonymous(
            EnvelopeType::Pairwise,
            id(0x42),
            b"opaque ciphertext".to_vec(),
        );

        assert_eq!(env.encode(), bytes);
        assert_eq!(SessionEnvelope::decode(&bytes), Ok(env));
    }

    #[test]
    fn empty_payload_is_valid() {
        let env = SessionEnvelope::new(EnvelopeType::Pairwise, id(1), id(2), Vec::new());
        let decoded = SessionEnvelope::decode(&env.encode()).unwrap();
        assert_eq!(decoded.payload, Vec::<u8>::new());
        assert_eq!(env.encode().len(), HEADER_SIZE);
    }

    #[test]
    fn decode_rejects_short() {
        assert_eq!(
            SessionEnvelope::decode(&[1u8; 10]),
            Err(EnvelopeError::MalformedEnvelope)
        );
    }

    #[test]
    fn decode_rejects_bad_version() {
        let mut bytes =
            SessionEnvelope::new(EnvelopeType::Pairwise, id(1), id(2), Vec::new()).encode();
        bytes[0] = 0x09;
        assert_eq!(
            SessionEnvelope::decode(&bytes),
            Err(EnvelopeError::MalformedEnvelope)
        );
    }

    #[test]
    fn decode_rejects_unknown_types() {
        let mut bytes =
            SessionEnvelope::new(EnvelopeType::Pairwise, id(1), id(2), Vec::new()).encode();
        for type_byte in [0, 1, 2, 3, 4, 5, 6, 9, 0xFF] {
            bytes[1] = type_byte;
            assert_eq!(
                SessionEnvelope::decode(&bytes),
                Err(EnvelopeError::MalformedEnvelope)
            );
        }
    }
}

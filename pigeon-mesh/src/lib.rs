//! The framing around every 1:1 item on a relay.
//!
//! A relay item is a [`MeshPacket`] (`version ‖ ttl ‖ packetID ‖ payload`)
//! whose payload is a [`SessionEnvelope`] (`version ‖ type ‖ sender ‖
//! recipient ‖ payload`, the sender always zero). The packet header dates from
//! when Pigeon also delivered over Bluetooth, and released apps still read it.
//!
//! Every client links this crate so all of them share one wire format. It
//! carries **opaque bytes** and performs **no cryptography**: payloads are
//! already ciphertext.

pub mod envelope;
pub mod packet;

pub use envelope::{EnvelopeError, EnvelopeType, SessionEnvelope};
pub use packet::{MeshError, MeshPacket};

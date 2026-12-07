//! Pigeon's transport-agnostic mesh layer.
//!
//! Every client links this crate so all of them share one wire format. It
//! carries **opaque bytes** and performs **no cryptography**: payloads are
//! already ciphertext, and the mesh only reads routing headers to deduplicate,
//! relay, fragment, and address.
//!
//! Three layers, each a deterministic fixed-width wire format, plus the
//! [`limits`] every client applies to them:
//!
//! - [`packet`] — the [`MeshPacket`] envelope (`version ‖ ttl ‖ packetID ‖
//!   payload`), the [`SeenCache`] for duplicate suppression, and the
//!   [`MeshRouter`] flood-routing decision (deliver and/or relay).
//! - [`fragment`] — [`Fragment`]ing logical messages into BLE-sized pieces, and
//!   [`reassembly`], which puts them back together, tolerant of
//!   reorder/duplication and bounded in memory and time.
//! - [`envelope`] — the addressed [`SessionEnvelope`] (`version ‖ type ‖
//!   sender ‖ recipient ‖ payload`, the sender always zero) routed inside a
//!   packet's payload.

pub mod envelope;
pub mod fragment;
pub mod limits;
pub mod packet;
pub mod reassembly;

pub use envelope::{EnvelopeError, EnvelopeType, SessionEnvelope};
pub use fragment::{Fragment, FragmentationError, Fragmenter};
pub use packet::{MeshError, MeshPacket, MeshRouter, Reception, SeenCache};
pub use reassembly::Reassembler;

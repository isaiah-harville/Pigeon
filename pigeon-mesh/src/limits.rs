//! Size and time limits for carrying one message over the mesh.
//!
//! Every client reads these from here so senders and receivers agree. The
//! numbers come from the post-quantum object sizes in
//! `docs/design/post-quantum-migration-plan.md` (PQ-7).

use std::time::Duration;

/// Largest message, mesh packet header included, that is fragmented or
/// reassembled. It admits the largest measured commit (186,243 B, a policy
/// commit in a 128-member group) and a Welcome for a group of up to 12 members
/// (248,019 B). Larger messages, such as a 128-member Welcome (2.6 MB), go over
/// the relay instead: at one fragment per BLE round trip they would hold a link
/// for minutes.
pub const MAX_MESSAGE_BYTES: usize = 256 * 1024;

/// Incomplete messages kept per source. A sender writes one message's fragments
/// back to back, so a live link has one in flight; the rest is room for
/// messages cut short by a lost fragment until they expire.
pub const MAX_PENDING_MESSAGES_PER_SOURCE: usize = 8;

/// Sources whose incomplete messages are kept at once. It is above the number
/// of simultaneous BLE links CoreBluetooth keeps.
pub const MAX_SOURCES: usize = 16;

/// Incomplete messages kept across every source.
pub const MAX_PENDING_MESSAGES: usize = MAX_SOURCES * MAX_PENDING_MESSAGES_PER_SOURCE;

/// Fragment payload bytes kept across every source: one full-size message from
/// each of [`MAX_SOURCES`] at once (4 MiB).
pub const MAX_PENDING_BYTES: usize = MAX_SOURCES * MAX_MESSAGE_BYTES;

/// An incomplete message is dropped when no fragment for it has arrived for this
/// long. A live BLE link either delivers the next fragment within one connection
/// interval or reaches its supervision timeout (at most 6 s on iOS) and
/// disconnects, which drops the source's messages sooner.
pub const PARTIAL_MESSAGE_IDLE_TIMEOUT: Duration = Duration::from_secs(30);

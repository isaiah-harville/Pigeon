mod checkpoint;
mod execution;
mod group_creation;
mod group_devices;
mod group_invitation;
mod group_invite;
mod group_join;
mod group_messaging;
mod group_policy;
mod group_readmission;
mod group_recovery;
mod group_upgrade;
mod group_waiting;
mod group_welcome;
mod identity_check;
mod limits;
mod pairwise;
mod persons;
mod relay_signing;
mod release;
mod snapshot;
mod verified_policies;

pub use persons::{ItemCopy, LinkNotesFrom};
use snapshot::is_rejected_sequenced_input;

use std::sync::Mutex;

use crate::client::ClientSnapshot;
use crate::directory::PinnedDirectory;
use crate::group::PigeonGroupPolicy;
use crate::wire::proto;

const GROUP_SECURITY_REJECTED_COORDINATOR_ENTRY_CODE: u32 = 2;
const GROUP_SECURITY_MISSING_CHANGES_CODE: u32 = 3;
const GROUP_SECURITY_REMOVED_DEVICE_CODE: u32 = 4;
const GROUP_SECURITY_UNREAD_MAILBOX_CODE: u32 = 5;

pub struct PigeonClient<S, I> {
    store: S,
    identity: I,
    state: proto::ClientCheckpoint,
    verified_policies: verified_policies::VerifiedPolicies<PigeonGroupPolicy>,
    /// The snapshot of `state`. `execute` is the only place `state` changes,
    /// always to a new generation, so a snapshot taken at the current
    /// generation is still exact.
    snapshot: Mutex<Option<ClientSnapshot>>,
    /// Set by the host each time it opens the client, never stored: the keys
    /// ship in the host's app.
    directory: Option<PinnedDirectory>,
    /// Set by the host in the same way: whether it follows linked devices.
    reads_links: bool,
    /// Whose notes about linking a device are read now.
    link_notes_from: LinkNotesFrom,
}

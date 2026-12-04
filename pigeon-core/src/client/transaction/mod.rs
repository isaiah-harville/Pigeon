mod checkpoint;
mod execution;
mod group_creation;
mod group_invitation;
mod group_invite;
mod group_messaging;
mod group_policy;
mod group_recovery;
mod pairwise;
mod snapshot;

use snapshot::{is_rejected_sequenced_input, pairwise_account};

use crate::wire::proto;

const GROUP_SECURITY_REJECTED_COORDINATOR_ENTRY_CODE: u32 = 2;

pub struct PigeonClient<S, I> {
    store: S,
    identity: I,
    state: proto::ClientCheckpoint,
}

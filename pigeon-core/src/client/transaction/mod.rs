mod checkpoint;
mod execution;
mod group_creation;
mod group_invitation;
mod group_invite;
mod group_messaging;
mod group_policy;
mod group_recovery;
mod group_welcome;
mod pairwise;
mod relay_signing;
mod snapshot;
mod verified_policies;

use snapshot::is_rejected_sequenced_input;

use crate::group::PigeonGroupPolicy;
use crate::wire::proto;

const GROUP_SECURITY_REJECTED_COORDINATOR_ENTRY_CODE: u32 = 2;

pub struct PigeonClient<S, I> {
    store: S,
    identity: I,
    state: proto::ClientCheckpoint,
    verified_policies: verified_policies::VerifiedPolicies<PigeonGroupPolicy>,
}

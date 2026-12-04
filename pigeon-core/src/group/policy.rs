use core::fmt;

use super::GroupId;
use crate::identity::{GroupMemberKeys, SigningPublicKey};

const PROTOCOL_VERSION: u32 = 2;
const POLICY_VERSION: u32 = 3;
const MIN_GROUP_MEMBERS: usize = 1;

mod context;
mod state;
mod transitions;

pub use transitions::validate_transition;

pub(crate) enum RelayCapabilityDelta {
    Grant,
    Revoke,
    PromoteAdmin,
    DemoteAdmin,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PigeonGroupPolicy {
    protocol_version: u32,
    policy_version: u32,
    group_id: GroupId,
    owner: SigningPublicKey,
    admins: Vec<SigningPublicKey>,
    members: Vec<SigningPublicKey>,
    member_keys: Vec<GroupMemberKeys>,
    name: String,
    relay_url: String,
    coordination_id: [u8; 32],
    coordinator_public_key: SigningPublicKey,
    mesh_enabled: bool,
    revision: u64,
    dissolved: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PolicyError {
    Unauthorized,
    InvalidRoster,
    InvalidName,
    InvalidRelay,
    InvalidRevision,
    UnsupportedVersion,
    Terminal,
    NoChange,
    UnexpectedTransition,
    Malformed,
}

impl fmt::Display for PolicyError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "group policy validation failed: {self:?}")
    }
}

impl std::error::Error for PolicyError {}

use core::fmt;

use super::GroupId;
use crate::identity::{GroupMemberKeys, SigningPublicKey};

const PROTOCOL_VERSION: u32 = 2;
/// Members are single devices.
const DEVICES_VERSION: u32 = 4;
/// Members are persons, whose devices follow signed lists (ADR 0018). A group
/// keeps the version it was made with: a member that knows only version 4
/// could not follow a change.
const PERSONS_VERSION: u32 = 5;
const MIN_GROUP_MEMBERS: usize = 1;

mod context;
mod device_transitions;
mod person_transitions;
mod persons;
#[cfg(test)]
mod persons_tests;
mod state;
mod transitions;
mod without_admins;
#[cfg(test)]
mod without_admins_tests;

pub(crate) use persons::GroupPersons;
pub use transitions::validate_transition;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PigeonGroupPolicy {
    protocol_version: u32,
    policy_version: u32,
    group_id: GroupId,
    /// The device that made the group. In a version 5 group it may have left.
    founder: SigningPublicKey,
    /// Sorted. In a version 5 group, every device of every admin.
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
    /// `Some` in a version 5 group.
    persons: Option<GroupPersons>,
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
    /// The commit carries a device list older than the one the group follows.
    StaleDeviceList,
    /// The group's members are persons, and this member's client only knows
    /// groups of single devices.
    MemberCannotFollow,
}

impl fmt::Display for PolicyError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        if *self == Self::MemberCannotFollow {
            return formatter.write_str(
                "this member's app only knows groups of single devices; they can join once it is \
                 updated and uses the same directory",
            );
        }
        write!(formatter, "group policy validation failed: {self:?}")
    }
}

impl std::error::Error for PolicyError {}

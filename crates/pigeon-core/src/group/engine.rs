use super::{CoordinatorBinding, GroupId, PendingMutation, PigeonGroupPolicy};

mod admission;
mod creation;
pub(crate) use admission::{FoundingPersons, admit_member};
pub(crate) use creation::JoinedGroup;
pub(crate) use mutation::carries_proposal;
mod mutation;
mod persons;
pub(crate) use persons::AdmittedMaterial;
mod removal;
mod roster;
#[cfg(test)]
mod tests;

#[derive(Clone, Debug)]
pub struct GroupEngine {
    group_id: GroupId,
    policy: PigeonGroupPolicy,
    epoch: u64,
    pending: Option<PendingMutation>,
}

pub struct GroupCreationConfig {
    pub group_id: GroupId,
    pub name: String,
    pub relay_url: String,
    pub coordinator: CoordinatorBinding,
}

use crate::directory::{DeviceEvidence, PersonId};
use crate::identity::{GroupMemberKeys, SigningPublicKey};

pub type Actor = SigningPublicKey;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GroupAction {
    /// Adds every listed member in one policy revision. The whole batch is
    /// accepted or refused.
    Add {
        actor: Actor,
        member_keys: Vec<GroupMemberKeys>,
    },
    /// Adds persons to a version 5 or 6 group. `evidence` says for each one with
    /// an account or linked devices which of the devices in `member_keys` are theirs.
    AddPersons {
        actor: Actor,
        member_keys: Vec<GroupMemberKeys>,
        evidence: Vec<DeviceEvidence>,
    },
    /// Removes a member. In a version 5 or 6 group, every device of theirs.
    Remove {
        actor: Actor,
        subject: SigningPublicKey,
    },
    /// Removes a person of a version 5 or 6 group, also one with no device in it.
    RemovePerson {
        actor: Actor,
        person: PersonId,
    },
    /// Makes a person's leaves follow `evidence`: removes the devices it does not
    /// count any more, and adds `member_keys`, which it must name. Devices it names may
    /// still be missing.
    SyncDevices {
        actor: Actor,
        evidence: DeviceEvidence,
        member_keys: Vec<GroupMemberKeys>,
    },
    /// Removes every admin device, when `evidence` names none of them any more, and
    /// moves the group to the relay mailbox `coordination_id`, which those devices
    /// have no part in. Any member may commit it.
    DropLostAdmins {
        actor: Actor,
        evidence: Vec<DeviceEvidence>,
        coordination_id: [u8; 32],
    },
    /// Removes a device that `actor`, an older one of the same person, says is
    /// not theirs.
    RejectDevice {
        actor: Actor,
        committer: Actor,
        device: Box<SigningPublicKey>,
    },
    Leave {
        actor: Actor,
        committer: Actor,
    },
    Promote {
        actor: Actor,
        subject: SigningPublicKey,
    },
    Demote {
        actor: Actor,
        subject: SigningPublicKey,
    },
    Rename {
        actor: Actor,
        name: String,
    },
    /// Sets [`PigeonGroupPolicy::mesh_enabled`], as a member on an older version
    /// may. No command of this client does.
    #[doc(hidden)]
    SetMesh {
        actor: Actor,
        enabled: bool,
    },
    SetRelay {
        actor: Actor,
        relay_url: String,
    },
    Dissolve {
        actor: Actor,
    },
}

impl GroupAction {
    /// The member who commits the change: the actor, unless they proposed it for
    /// an admin to commit.
    pub(crate) fn committer(&self) -> Actor {
        match self {
            Self::Leave { committer, .. } | Self::RejectDevice { committer, .. } => *committer,
            Self::Add { actor, .. }
            | Self::AddPersons { actor, .. }
            | Self::Remove { actor, .. }
            | Self::RemovePerson { actor, .. }
            | Self::SyncDevices { actor, .. }
            | Self::DropLostAdmins { actor, .. }
            | Self::Promote { actor, .. }
            | Self::Demote { actor, .. }
            | Self::Rename { actor, .. }
            | Self::SetMesh { actor, .. }
            | Self::SetRelay { actor, .. }
            | Self::Dissolve { actor } => *actor,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PolicyEventKind {
    MemberAdded,
    MemberRemoved,
    MemberLeft,
    AdminPromoted,
    AdminDemoted,
    NameChanged,
    MeshChanged,
    RelayChanged,
    Dissolved,
    DevicesChanged,
    DeviceRejected,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PolicyEvent {
    pub kind: PolicyEventKind,
    pub actor: Actor,
    /// The members a membership or admin change names, sorted. Several only
    /// for `MemberAdded`.
    pub subjects: Vec<SigningPublicKey>,
    /// The devices that `DevicesChanged` takes out of the group, sorted. Its
    /// `subjects` are those it adds.
    pub removed: Vec<SigningPublicKey>,
    /// In a version 5 or 6 group, whom a change to one person is about.
    pub person: Option<PersonId>,
    pub revision: u64,
}

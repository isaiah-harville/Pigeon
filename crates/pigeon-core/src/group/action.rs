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
    Remove {
        actor: Actor,
        subject: SigningPublicKey,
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
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PolicyEvent {
    pub kind: PolicyEventKind,
    pub actor: Actor,
    /// The members a membership or admin change names, sorted. Several only
    /// for `MemberAdded`.
    pub subjects: Vec<SigningPublicKey>,
    pub revision: u64,
}

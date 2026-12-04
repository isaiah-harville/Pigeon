use crate::identity::{GroupMemberKeys, SigningPublicKey};

pub type Actor = SigningPublicKey;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GroupAction {
    Add {
        actor: Actor,
        member_keys: Box<GroupMemberKeys>,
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
    pub subject: Option<SigningPublicKey>,
    pub revision: u64,
}

use super::ClientCommand;
use crate::Error;
use crate::directory::PersonId;
use crate::group::GroupId;
use crate::identity::SigningPublicKey;
use crate::wire::proto;

impl ClientCommand {
    pub fn create_group(
        command_id: impl Into<String>,
        name: impl Into<String>,
        member_identities: Vec<SigningPublicKey>,
        relay_url: impl Into<String>,
        coordinator_public_key: SigningPublicKey,
    ) -> Result<Self, Error> {
        Self::from_body(
            command_id.into(),
            proto::client_command::Body::CreateGroup(proto::CreateGroup {
                name: name.into(),
                member_identities: member_identities
                    .into_iter()
                    .map(|identity| identity.to_vec())
                    .collect(),
                relay_url: relay_url.into(),
                coordinator_public_key: coordinator_public_key.to_vec(),
            }),
        )
    }

    /// Sends queued delivery receipts for `group_id`, or for every group.
    pub fn flush_group_acknowledgements(
        command_id: impl Into<String>,
        group_id: Option<GroupId>,
    ) -> Result<Self, Error> {
        Self::from_body(
            command_id.into(),
            proto::client_command::Body::FlushGroupAcknowledgements(
                proto::FlushGroupAcknowledgements {
                    group_id: group_id.map_or_else(Vec::new, |id| id.as_bytes().to_vec()),
                },
            ),
        )
    }

    pub fn confirm_group_relay_authorization(
        command_id: impl Into<String>,
        group_id: GroupId,
        capability_id: [u8; 32],
    ) -> Result<Self, Error> {
        Self::from_body(
            command_id.into(),
            proto::client_command::Body::ConfirmGroupRelayAuthorization(
                proto::ConfirmGroupRelayAuthorization {
                    group_id: group_id.as_bytes().to_vec(),
                    capability_id: capability_id.to_vec(),
                },
            ),
        )
    }

    pub fn recover_group(
        command_id: impl Into<String>,
        recovery_certificate: Vec<u8>,
    ) -> Result<Self, Error> {
        Self::from_body(
            command_id.into(),
            proto::client_command::Body::RecoverGroup(proto::RecoverGroup {
                recovery_certificate,
            }),
        )
    }

    pub fn begin_group_recovery(
        command_id: impl Into<String>,
        group_id: GroupId,
        replacement_relay_url: impl Into<String>,
        replacement_coordination_id: [u8; 32],
        replacement_coordinator_public_key: SigningPublicKey,
    ) -> Result<Self, Error> {
        Self::from_body(
            command_id.into(),
            proto::client_command::Body::BeginGroupRecovery(proto::BeginGroupRecovery {
                group_id: group_id.as_bytes().to_vec(),
                replacement_relay_url: replacement_relay_url.into(),
                replacement_coordination_id: replacement_coordination_id.to_vec(),
                replacement_coordinator_public_key: replacement_coordinator_public_key.to_vec(),
            }),
        )
    }

    pub fn apply_pairwise_control(
        command_id: impl Into<String>,
        envelope: Vec<u8>,
    ) -> Result<Self, Error> {
        Self::apply_inbound_by_command_id(command_id, proto::OutboundKind::Pairwise, envelope)
    }

    /// Joins from the bytes of a fetched Welcome drop. The core accepts them
    /// only if a pending fetch's notice names their hash.
    pub fn apply_group_welcome_drop(
        command_id: impl Into<String>,
        welcome: Vec<u8>,
    ) -> Result<Self, Error> {
        Self::apply_inbound_by_command_id(command_id, proto::OutboundKind::GroupWelcome, welcome)
    }

    pub fn apply_group_message(
        command_id: impl Into<String>,
        ciphertext: Vec<u8>,
    ) -> Result<Self, Error> {
        Self::apply_inbound_by_command_id(command_id, proto::OutboundKind::GroupMessage, ciphertext)
    }

    pub fn apply_group_coordinator_candidate(
        command_id: impl Into<String>,
        candidate: Vec<u8>,
    ) -> Result<Self, Error> {
        Self::apply_inbound_by_command_id(
            command_id,
            proto::OutboundKind::GroupCoordinator,
            candidate,
        )
    }

    fn apply_inbound_by_command_id(
        command_id: impl Into<String>,
        kind: proto::OutboundKind,
        payload: Vec<u8>,
    ) -> Result<Self, Error> {
        let command_id = command_id.into();
        Self::apply_inbound(command_id.clone(), command_id, kind, payload)
    }

    fn apply_inbound(
        command_id: String,
        request_id: String,
        kind: proto::OutboundKind,
        payload: Vec<u8>,
    ) -> Result<Self, Error> {
        Self::from_body(
            command_id,
            proto::client_command::Body::ApplyInbound(proto::ApplyInbound {
                kind: kind as i32,
                payload,
                request_id,
                now_ms: 0,
                former_mailbox: Vec::new(),
            }),
        )
    }

    pub fn send_group_text(
        command_id: impl Into<String>,
        group_id: GroupId,
        body: Vec<u8>,
        reply_to_message_id: impl Into<String>,
    ) -> Result<Self, Error> {
        let command_id = command_id.into();
        Self::from_body(
            command_id.clone(),
            proto::client_command::Body::SendGroupMessage(proto::SendGroupMessage {
                group_id: group_id.as_bytes().to_vec(),
                message_id: command_id,
                body,
                reply_to_message_id: reply_to_message_id.into(),
                sender_timestamp_ms: 0,
                attachments: Vec::new(),
                link_preview: None,
            }),
        )
    }

    pub fn send_group_edit(
        command_id: impl Into<String>,
        group_id: GroupId,
        target_message_id: impl Into<String>,
        body: Vec<u8>,
        sender_timestamp_ms: i64,
    ) -> Result<Self, Error> {
        Self::from_body(
            command_id.into(),
            proto::client_command::Body::SendGroupEdit(proto::SendGroupEdit {
                group_id: group_id.as_bytes().to_vec(),
                target_message_id: target_message_id.into(),
                body,
                sender_timestamp_ms,
            }),
        )
    }

    pub fn send_group_deletion(
        command_id: impl Into<String>,
        group_id: GroupId,
        target_message_id: impl Into<String>,
        sender_timestamp_ms: i64,
    ) -> Result<Self, Error> {
        Self::from_body(
            command_id.into(),
            proto::client_command::Body::SendGroupDeletion(proto::SendGroupDeletion {
                group_id: group_id.as_bytes().to_vec(),
                target_message_id: target_message_id.into(),
                sender_timestamp_ms,
            }),
        )
    }

    /// One read receipt for `messages`, each named by its original sender's
    /// root key and its message id.
    pub fn send_group_read_receipts(
        command_id: impl Into<String>,
        group_id: GroupId,
        messages: Vec<(SigningPublicKey, String)>,
    ) -> Result<Self, Error> {
        Self::from_body(
            command_id.into(),
            proto::client_command::Body::SendGroupReadReceipts(proto::SendGroupReadReceipts {
                group_id: group_id.as_bytes().to_vec(),
                messages: messages
                    .into_iter()
                    .map(|(sender, message_id)| proto::GroupReadMessage {
                        original_sender_identity: sender.to_vec(),
                        message_id,
                    })
                    .collect(),
            }),
        )
    }

    pub fn send_group_typing(
        command_id: impl Into<String>,
        group_id: GroupId,
        typing: bool,
    ) -> Result<Self, Error> {
        Self::from_body(
            command_id.into(),
            proto::client_command::Body::SendGroupTyping(proto::SendGroupTyping {
                group_id: group_id.as_bytes().to_vec(),
                typing,
            }),
        )
    }

    /// Sets this member's reaction to `target_message_id`, or removes it when
    /// `reaction` is `None`.
    pub fn send_group_reaction(
        command_id: impl Into<String>,
        group_id: GroupId,
        target_message_id: impl Into<String>,
        reaction: Option<&str>,
    ) -> Result<Self, Error> {
        Self::from_body(
            command_id.into(),
            proto::client_command::Body::SendGroupReaction(proto::SendGroupReaction {
                group_id: group_id.as_bytes().to_vec(),
                target_message_id: target_message_id.into(),
                reaction: reaction.unwrap_or_default().to_owned(),
                sender_timestamp_ms: 0,
            }),
        )
    }

    pub fn rename_group(
        command_id: impl Into<String>,
        group_id: GroupId,
        name: impl Into<String>,
    ) -> Result<Self, Error> {
        Self::change_group_policy(
            command_id,
            group_id,
            proto::GroupPolicyChangeKind::NameChanged,
            Vec::new(),
            name.into(),
        )
    }

    pub fn promote_group_admin(
        command_id: impl Into<String>,
        group_id: GroupId,
        subject: SigningPublicKey,
    ) -> Result<Self, Error> {
        Self::change_group_policy(
            command_id,
            group_id,
            proto::GroupPolicyChangeKind::AdminPromoted,
            subject.to_vec(),
            String::new(),
        )
    }

    pub fn remove_group_member(
        command_id: impl Into<String>,
        group_id: GroupId,
        subject: SigningPublicKey,
    ) -> Result<Self, Error> {
        Self::change_group_policy(
            command_id,
            group_id,
            proto::GroupPolicyChangeKind::MemberRemoved,
            subject.to_vec(),
            String::new(),
        )
    }

    pub fn add_group_member(
        command_id: impl Into<String>,
        group_id: GroupId,
        subject: SigningPublicKey,
    ) -> Result<Self, Error> {
        Self::change_group_policy(
            command_id,
            group_id,
            proto::GroupPolicyChangeKind::MemberAdded,
            subject.to_vec(),
            String::new(),
        )
    }

    /// Takes the next steps to make a person's devices in a group follow their
    /// device list. It does nothing when none is left. `own_relay_urls` is where
    /// the devices whose chat this opens answer.
    pub fn sync_group_devices(
        command_id: impl Into<String>,
        group_id: GroupId,
        person: PersonId,
        now_ms: i64,
        own_relay_urls: Vec<String>,
    ) -> Result<Self, Error> {
        Self::from_body(
            command_id.into(),
            proto::client_command::Body::SyncGroupDevices(proto::SyncGroupDevices {
                group_id: group_id.as_bytes().to_vec(),
                person_id: person.to_bytes(),
                now_ms,
                own_relay_urls,
            }),
        )
    }

    /// Refuses the commit a group waits at, for a directory key the host will
    /// not pin. The group goes on once the entry is applied again.
    pub fn refuse_group_commit(
        command_id: impl Into<String>,
        group_id: GroupId,
        signer_id: Vec<u8>,
    ) -> Result<Self, Error> {
        Self::from_body(
            command_id.into(),
            proto::client_command::Body::RefuseGroupCommit(proto::RefuseGroupCommit {
                group_id: group_id.as_bytes().to_vec(),
                signer_id,
            }),
        )
    }

    /// Upgrades a group of devices to a new group of linked people. It happens once
    /// every member's client can follow and has answered.
    pub fn upgrade_group(
        command_id: impl Into<String>,
        group_id: GroupId,
        coordinator_public_key: SigningPublicKey,
    ) -> Result<Self, Error> {
        Self::from_body(
            command_id.into(),
            proto::client_command::Body::UpgradeGroup(proto::UpgradeGroup {
                group_id: group_id.as_bytes().to_vec(),
                coordinator_public_key: coordinator_public_key.to_vec(),
            }),
        )
    }

    pub fn cancel_group_upgrade(
        command_id: impl Into<String>,
        group_id: GroupId,
    ) -> Result<Self, Error> {
        Self::from_body(
            command_id.into(),
            proto::client_command::Body::CancelGroupUpgrade(proto::CancelGroupUpgrade {
                group_id: group_id.as_bytes().to_vec(),
            }),
        )
    }

    /// Gives up a mailbox the group left, because the relay lets this device read
    /// no more of it. The group's host gets a warning.
    pub fn close_former_group_mailbox(
        command_id: impl Into<String>,
        group_id: GroupId,
        coordination_id: [u8; 32],
    ) -> Result<Self, Error> {
        Self::from_body(
            command_id.into(),
            proto::client_command::Body::CloseFormerGroupMailbox(proto::CloseFormerGroupMailbox {
                group_id: group_id.as_bytes().to_vec(),
                coordination_id: coordination_id.to_vec(),
            }),
        )
    }

    pub fn leave_group(command_id: impl Into<String>, group_id: GroupId) -> Result<Self, Error> {
        Self::change_group_policy(
            command_id,
            group_id,
            proto::GroupPolicyChangeKind::MemberLeft,
            Vec::new(),
            String::new(),
        )
    }

    fn change_group_policy(
        command_id: impl Into<String>,
        group_id: GroupId,
        kind: proto::GroupPolicyChangeKind,
        subject_identity: Vec<u8>,
        string_value: String,
    ) -> Result<Self, Error> {
        Self::from_body(
            command_id.into(),
            proto::client_command::Body::ChangeGroupPolicy(proto::ChangeGroupPolicy {
                group_id: group_id.as_bytes().to_vec(),
                kind: kind as i32,
                subject_identity,
                string_value,
            }),
        )
    }
}

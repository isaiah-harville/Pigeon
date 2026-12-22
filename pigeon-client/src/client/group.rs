// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! The groups API: create a group with contacts, send to it, change its
//! membership and settings, and read the core's group events as host events.
//!
//! Group and member ids are hex. Every change is a core command; the relay
//! coordinator orders it, and the change lands, on every member, when its
//! `GroupChanged` event arrives. The host wakes the hub after each call.

use pigeon_core::{
    wire_proto as proto, ClientCommand, MemberId, SigningPublicKey, MAX_GROUP_APPLICATION_BYTES,
    MAX_GROUP_MEMBERS,
};
use prost::Message;

use super::events::{attachments, Reading};
use super::group_sends::group_send_command;
use super::send::{message_body, pointers};
use super::{new_uuid, now_ms, Client, ClientError, Contact, GroupError, Relationship};
use crate::attachment::Attachment;
use crate::card;
use crate::event::{EventBody, GroupChange, LinkPreview};
use crate::route;

/// One group as this device sees it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Group {
    pub group_id: String,
    pub name: String,
    pub relay_url: String,
    pub owner: String,
    pub admins: Vec<String>,
    /// Every member, this user and the admins included.
    pub members: Vec<String>,
    /// Contacts the creator still adds, in batches, after creating a large
    /// group. Empty on every other member's device.
    pub pending_invitees: Vec<String>,
    pub dissolved: bool,
    /// This user asked to leave and waits for an admin to commit it.
    pub leaving: bool,
    /// A change this device made waits for the relay coordinator to order
    /// it, or for the group relay to take the capabilities it set.
    pub change_pending: bool,
    /// The MLS epoch and the policy revision. Two members whose epoch and
    /// revision match see the same roster, admins, and name.
    pub epoch: u64,
    pub revision: u64,
}

impl Group {
    fn of(state: proto::GroupState, pending: &[proto::OutboundItem]) -> Self {
        let change_pending = pending.iter().any(|item| match route::route(item) {
            Ok(route::Action::CoordinatorSubmit {
                coordination_id, ..
            }) => coordination_id.as_slice() == state.coordination_id,
            Ok(route::Action::GroupControl(control)) => {
                control.coordination_id == state.coordination_id
            }
            _ => false,
        });
        Self {
            group_id: hex::encode(&state.group_id),
            name: card::sanitize_name(&state.name),
            relay_url: state.relay_url,
            owner: member_hex(&state.owner_identity).unwrap_or_default(),
            admins: members_hex(&state.admin_identities),
            members: members_hex(&state.member_identities),
            pending_invitees: members_hex(&state.pending_invitee_identities),
            dissolved: state.dissolved,
            leaving: state.local_leave_pending,
            change_pending,
            epoch: state.epoch,
            revision: state.policy_revision,
        }
    }
}

impl Client {
    /// Every group on this device, including dissolved ones and ones this
    /// user has left.
    pub fn groups(&self) -> Result<Vec<Group>, ClientError> {
        let snapshot = self.snapshot()?;
        let pending = snapshot.pending_outbound;
        Ok(snapshot
            .groups
            .into_iter()
            .map(|state| Group::of(state, &pending))
            .collect())
    }

    pub fn group(&self, group_id: &str) -> Result<Group, ClientError> {
        self.groups()?
            .into_iter()
            .find(|group| group.group_id == group_id)
            .ok_or_else(|| GroupError::UnknownGroup(group_id.to_owned()).into())
    }

    /// Starts a group of this user and `members` on the group relay
    /// `relay_url`, whose coordinator key the host read with
    /// [`crate::group_relay::coordinator_key`]. Each member must be a
    /// contact with an open chat. The group forms once every member has
    /// answered over that chat; its `GroupCreated` event names it. A large
    /// group forms with as many members as fit one commit, and the rest are
    /// added in batches after it.
    pub fn create_group(
        &mut self,
        name: &str,
        members: &[Contact],
        relay_url: &str,
        coordinator: SigningPublicKey,
    ) -> Result<(), ClientError> {
        if members.len() >= MAX_GROUP_MEMBERS {
            return Err(GroupError::TooManyMembers {
                max: MAX_GROUP_MEMBERS,
            }
            .into());
        }
        let contacts = self.snapshot()?.pairwise_contacts;
        let mut identities = Vec::with_capacity(members.len());
        for (index, member) in members.iter().enumerate() {
            if members[..index]
                .iter()
                .any(|earlier| earlier.member_id == member.member_id)
            {
                return Err(GroupError::DuplicateMember(member.name.clone()).into());
            }
            identities.push(self.member_identity(member, &contacts)?);
        }
        self.execute(ClientCommand::create_group(
            format!("create-group:{}", new_uuid()),
            name,
            identities,
            relay_url,
            coordinator,
            false,
        )?)
    }

    /// Queues a text to the group and returns its message id, which its
    /// `Sent` event names later. The host records the text itself.
    pub fn send_group_text(&mut self, group_id: &str, text: &str) -> Result<String, ClientError> {
        self.send_group_message(group_id, text, &[], None)
    }

    /// Queues a text with attachments the group relay already stores (see
    /// [`crate::attachment`]) and returns its message id. The text may be
    /// empty when there is an attachment.
    ///
    /// `id` is a UUID that names this call. The message id is the core's own,
    /// so record what this returns; after a crash before that, calling again
    /// with the same `id` returns the message id again and sends nothing twice.
    pub fn send_group_message(
        &mut self,
        group_id: &str,
        text: &str,
        attachments: &[Attachment],
        id: Option<&str>,
    ) -> Result<String, ClientError> {
        if let Some(id) = id {
            if let Some(message_id) = self.group_send(id)? {
                return Ok(message_id);
            }
        }
        let text = message_body(text, MAX_GROUP_APPLICATION_BYTES, !attachments.is_empty())?;
        let state = self.active_group(group_id)?;
        let command_id = match id {
            Some(id) => group_send_command(id),
            None => format!("send-group-message:{}", new_uuid()),
        };
        let command = proto::ClientCommand {
            version: pigeon_core::PROTOCOL_VERSION,
            command_id: command_id.clone(),
            body: Some(proto::client_command::Body::SendGroupMessage(
                proto::SendGroupMessage {
                    group_id: state.group_id,
                    message_id: command_id,
                    body: text.as_bytes().to_vec(),
                    reply_to_message_id: String::new(),
                    sender_timestamp_ms: now_ms(),
                    attachments: pointers(attachments),
                    link_preview: None,
                },
            )),
        };
        let output = self
            .core
            .execute(ClientCommand::decode(&command.encode_to_vec())?)?;
        let message_id = output
            .events
            .iter()
            .filter_map(|event| proto::AppEvent::decode(event.encode().as_slice()).ok())
            .find_map(|event| match event.body {
                Some(proto::app_event::Body::GroupMessageReceived(sent)) => Some(sent.message_id),
                _ => None,
            })
            .ok_or(ClientError::NotAllowed(
                "that id was already used for an earlier message; choose a new one",
            ))?;
        if let Some(id) = id {
            self.note_group_send(id, &message_id)?;
        }
        Ok(message_id)
    }

    /// Adds a contact to the group. The core adds one member per commit, so
    /// a second call before the first lands is refused with
    /// [`GroupError::Busy`].
    pub fn add_group_member(
        &mut self,
        group_id: &str,
        member: &Contact,
    ) -> Result<(), ClientError> {
        let state = self.active_group(group_id)?;
        if state
            .member_identities
            .iter()
            .any(|identity| member_hex(identity).as_deref() == Some(member.member_id.as_str()))
        {
            return Err(GroupError::AlreadyMember(member.name.clone()).into());
        }
        let identity = self.member_identity(member, &self.snapshot()?.pairwise_contacts)?;
        self.change_group(
            state,
            proto::GroupPolicyChangeKind::MemberAdded,
            identity.to_vec(),
            String::new(),
        )
    }

    pub fn remove_group_member(
        &mut self,
        group_id: &str,
        member_id: &str,
    ) -> Result<(), ClientError> {
        self.change_member(
            group_id,
            member_id,
            proto::GroupPolicyChangeKind::MemberRemoved,
        )
    }

    pub fn promote_group_admin(
        &mut self,
        group_id: &str,
        member_id: &str,
    ) -> Result<(), ClientError> {
        self.change_member(
            group_id,
            member_id,
            proto::GroupPolicyChangeKind::AdminPromoted,
        )
    }

    pub fn demote_group_admin(
        &mut self,
        group_id: &str,
        member_id: &str,
    ) -> Result<(), ClientError> {
        self.change_member(
            group_id,
            member_id,
            proto::GroupPolicyChangeKind::AdminDemoted,
        )
    }

    pub fn rename_group(&mut self, group_id: &str, name: &str) -> Result<(), ClientError> {
        let state = self.active_group(group_id)?;
        self.change_group(
            state,
            proto::GroupPolicyChangeKind::NameChanged,
            Vec::new(),
            name.to_owned(),
        )
    }

    /// Asks the group's other admins to remove this user. The request is a
    /// group relay entry, so it needs no 1:1 chat with an admin, and it is
    /// sent again at each new epoch until one commits it. The group's
    /// `leaving` is true until then.
    pub fn leave_group(&mut self, group_id: &str) -> Result<(), ClientError> {
        let state = self.active_group(group_id)?;
        let left = self.change_group(
            state,
            proto::GroupPolicyChangeKind::MemberLeft,
            Vec::new(),
            String::new(),
        );
        match left {
            Err(ClientError::Group(GroupError::RosterRefused)) => {
                Err(GroupError::NoOtherAdmin.into())
            }
            other => other,
        }
    }

    /// Ends the group for every member. Only an admin can.
    pub fn dissolve_group(&mut self, group_id: &str) -> Result<(), ClientError> {
        let state = self.active_group(group_id)?;
        self.change_group(
            state,
            proto::GroupPolicyChangeKind::Dissolved,
            Vec::new(),
            String::new(),
        )
    }

    fn change_member(
        &mut self,
        group_id: &str,
        member_id: &str,
        kind: proto::GroupPolicyChangeKind,
    ) -> Result<(), ClientError> {
        let state = self.active_group(group_id)?;
        let subject = state
            .member_identities
            .iter()
            .find(|identity| member_hex(identity).as_deref() == Some(member_id))
            .cloned()
            .ok_or_else(|| GroupError::UnknownMember(member_id.to_owned()))?;
        self.change_group(state, kind, subject, String::new())
    }

    fn change_group(
        &mut self,
        state: proto::GroupState,
        kind: proto::GroupPolicyChangeKind,
        subject_identity: Vec<u8>,
        string_value: String,
    ) -> Result<(), ClientError> {
        self.execute_proto(
            format!("change-group-policy:{}", new_uuid()),
            proto::client_command::Body::ChangeGroupPolicy(proto::ChangeGroupPolicy {
                group_id: state.group_id,
                kind: kind as i32,
                subject_identity,
                string_value,
                bool_value: false,
            }),
        )
    }

    /// The group, if this user is still a member and it is not dissolved.
    pub(super) fn active_group(&self, group_id: &str) -> Result<proto::GroupState, ClientError> {
        let unknown = || GroupError::UnknownGroup(group_id.to_owned());
        let id = hex::decode(group_id).map_err(|_| unknown())?;
        let state = self
            .snapshot()?
            .groups
            .into_iter()
            .find(|state| state.group_id == id)
            .ok_or_else(unknown)?;
        let me = self.public_identity();
        if state.dissolved
            || !state
                .member_identities
                .iter()
                .any(|identity| identity == me.as_slice())
        {
            return Err(GroupError::Inactive.into());
        }
        Ok(state)
    }

    /// The root key of a contact who can join a group: a mutual contact
    /// whose chat is open.
    fn member_identity(
        &self,
        member: &Contact,
        contacts: &[proto::PairwiseContactState],
    ) -> Result<SigningPublicKey, ClientError> {
        let id = member.member()?;
        let current = self
            .find_by_member(&id)
            .ok_or_else(|| ClientError::UnknownContact(member.name.clone()))?;
        if current.relationship != Relationship::Contact {
            return Err(GroupError::NotAContact(current.name.clone()).into());
        }
        contacts
            .iter()
            .find(|state| state.member_id == id.as_bytes())
            .and_then(|state| SigningPublicKey::from_bytes(&state.identity).ok())
            .ok_or_else(|| GroupError::NoChat(current.name.clone()).into())
    }

    /// A core group event as a host event. This device's own texts and
    /// reactions, and delivery progress, are settled without one.
    pub(super) fn read_group_event(&self, body: proto::app_event::Body) -> Reading {
        match group_event(body, &self.public_identity()) {
            Some(body) => Reading::of(body),
            None => Reading::NOTHING,
        }
    }
}

/// The host event for a core group event, or `None` when there is nothing
/// for a host or a key in it does not parse.
pub(super) fn group_event(
    body: proto::app_event::Body,
    me: &SigningPublicKey,
) -> Option<EventBody> {
    use proto::app_event::Body;
    if let Some(change) = super::changes::group_change(&body, &MemberId::of(me)) {
        return Some(change);
    }
    let mine = |identity: &[u8]| identity == me.as_slice();
    Some(match body {
        Body::GroupCreated(created) => EventBody::GroupCreated {
            group_id: hex::encode(&created.group_id),
            name: card::sanitize_name(&created.name),
            owner: member_hex(&created.owner_identity)?,
        },
        Body::GroupMessageReceived(received) if !mine(&received.sender_identity) => {
            EventBody::GroupMessage {
                group_id: hex::encode(&received.group_id),
                from: member_hex(&received.sender_identity)?,
                message_id: received.message_id,
                text: card::sanitize_message(&String::from_utf8_lossy(&received.body)),
                link_preview: received.link_preview.map(LinkPreview::from_wire),
                attachments: attachments(&received.attachments),
            }
        }
        Body::GroupReactionReceived(reaction) if !mine(&reaction.sender_identity) => {
            EventBody::GroupActivity {
                group_id: hex::encode(&reaction.group_id),
                from: member_hex(&reaction.sender_identity)?,
                activity_id: reaction.message_id,
                text: if reaction.reaction.is_empty() {
                    "removed a reaction".into()
                } else {
                    format!("reacted {}", card::sanitize_message(&reaction.reaction))
                },
            }
        }
        Body::GroupPolicyChanged(changed) => EventBody::GroupChanged {
            group_id: hex::encode(&changed.group_id),
            by: member_hex(&changed.actor_identity)?,
            change: change(&changed)?,
        },
        Body::GroupInviteeNotAdded(dropped) => EventBody::GroupInviteeNotAdded {
            group_id: hex::encode(&dropped.group_id),
            member: member_hex(&dropped.invitee_identity)?,
            reason: card::sanitize_message(&dropped.reason),
        },
        Body::GroupSecurityWarning(warning) => EventBody::GroupSecurityWarning {
            group_id: hex::encode(&warning.group_id),
            code: warning.code,
            evidence: hex::encode(&warning.evidence_id),
        },
        Body::GroupMessageReceived(_)
        | Body::GroupReactionReceived(_)
        | Body::GroupDeliveryChanged(_)
        | Body::GroupMessageEdited(_)
        | Body::GroupMessageDeleted(_)
        | Body::GroupMessagesRead(_)
        | Body::GroupTypingChanged(_)
        | Body::DirectApplicationReceived(_) => return None,
    })
}

fn change(changed: &proto::GroupPolicyChanged) -> Option<GroupChange> {
    use proto::GroupPolicyChangeKind as Kind;
    let subject = || member_hex(&changed.subject_identity);
    Some(match Kind::try_from(changed.kind).ok()? {
        Kind::MemberAdded => GroupChange::MemberAdded { member: subject()? },
        Kind::MemberRemoved => GroupChange::MemberRemoved { member: subject()? },
        Kind::MemberLeft => GroupChange::MemberLeft { member: subject()? },
        Kind::AdminPromoted => GroupChange::AdminPromoted { member: subject()? },
        Kind::AdminDemoted => GroupChange::AdminDemoted { member: subject()? },
        Kind::NameChanged => GroupChange::Renamed {
            name: card::sanitize_name(&changed.name),
        },
        Kind::RelayChanged => GroupChange::RelayChanged {
            relay_url: changed.relay_url.clone(),
        },
        Kind::MeshChanged => GroupChange::MeshChanged {
            enabled: changed.mesh_enabled,
        },
        Kind::Dissolved => GroupChange::Dissolved,
        Kind::Unspecified => return None,
    })
}

/// Hex of the member id of a root key, or `None` when the key does not parse.
pub(super) fn member_hex(identity: &[u8]) -> Option<String> {
    let key = SigningPublicKey::from_bytes(identity).ok()?;
    Some(hex::encode(MemberId::of(&key).as_bytes()))
}

fn members_hex(identities: &[Vec<u8>]) -> Vec<String> {
    identities
        .iter()
        .filter_map(|identity| member_hex(identity))
        .collect()
}

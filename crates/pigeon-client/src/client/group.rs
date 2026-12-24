// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! The groups API: create a group with contacts, send to it, change its
//! membership and settings, and read the core's group events as host events.
//!
//! Group and member ids are hex. Every change is a core command; the relay
//! coordinator orders it, and the change lands, on every member, when its
//! `GroupChanged` event arrives. The host wakes the hub after each call.

use pigeon_core::{
    ClientCommand, MAX_GROUP_APPLICATION_BYTES, MAX_GROUP_MEMBERS, MemberId, SigningPublicKey,
    wire_proto as proto,
};
use prost::Message;

use super::changes::group_change;
use super::content::{check_group_message_id, explain_preview, shown_reaction};
use super::events::{Reading, attachments};
use super::group_devices::{
    GroupPerson, HeldChange, Members, device_event, held_change, persons_of, shown_person,
};
use super::group_sends::group_send_command;
use super::group_upgrade::is_upgraded;
use super::send::{message_body, pointers};
use super::{Client, ClientError, Contact, Draft, GroupError, new_uuid, now_ms};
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
    /// Who the members are, when the group's members are persons: then
    /// `members`, `admins`, and `owner` name devices. Empty in a group of
    /// devices.
    pub persons: Vec<GroupPerson>,
    /// The change the group waits at. While it does, nothing is read or sent
    /// here.
    pub held: Option<HeldChange>,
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
            Ok(route::Action::GroupRegistration { registration, .. }) => {
                let own = &state.capability_public_key;
                let mut keys = registration.capabilities.iter();
                registration.coordination_id != state.coordination_id
                    && keys.any(|capability| capability.public_key == *own)
            }
            _ => false,
        });
        Self {
            persons: persons_of(&state),
            held: state.held_commit.as_ref().and_then(held_change),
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
    ///
    /// Someone who linked several devices joins with each one that has a chat
    /// with this device, and so does this user.
    pub fn create_group(
        &mut self,
        name: &str,
        members: &[Contact],
        relay_url: &str,
        coordinator: SigningPublicKey,
    ) -> Result<(), ClientError> {
        check_size(members.len())?;
        self.check_group_room(members)?;
        let mut identities = self.own_devices_to_invite()?;
        for (index, member) in members.iter().enumerate() {
            if members[..index]
                .iter()
                .any(|earlier| earlier.member_id == member.member_id)
            {
                return Err(GroupError::DuplicateMember(member.name.clone()).into());
            }
            for identity in self.devices_to_invite(member)? {
                if !identities.contains(&identity) {
                    identities.push(identity);
                }
            }
        }
        check_size(identities.len())?;
        self.execute(ClientCommand::create_group(
            format!("create-group:{}", new_uuid()),
            name,
            identities,
            relay_url,
            coordinator,
        )?)
    }

    /// Queues a text to the group and returns its message id, which its
    /// `Sent` event names later. The host records the text itself.
    pub fn send_group_text(&mut self, group_id: &str, text: &str) -> Result<String, ClientError> {
        self.send_group_message(group_id, &text.into(), None, None)
    }

    /// Queues a message and returns its message id. `reply_to` is the id of
    /// the group message it answers.
    ///
    /// `id` is a UUID that names this call. The message id is the core's own,
    /// so record what this returns; after a crash before that, calling again
    /// with the same `id` returns the message id again and sends nothing twice.
    pub fn send_group_message(
        &mut self,
        group_id: &str,
        draft: &Draft,
        reply_to: Option<&str>,
        id: Option<&str>,
    ) -> Result<String, ClientError> {
        if let Some(id) = id {
            if let Some(message_id) = self.group_send(id)? {
                return Ok(message_id);
            }
        }
        let text = message_body(
            &draft.text,
            MAX_GROUP_APPLICATION_BYTES,
            !draft.attachments.is_empty(),
        )?;
        reply_to.map_or(Ok(()), check_group_message_id)?;
        let state = self.active_group(group_id)?;
        let persons = state.persons;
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
                    reply_to_message_id: reply_to.unwrap_or_default().to_owned(),
                    sender_timestamp_ms: now_ms(),
                    attachments: pointers(&draft.attachments),
                    link_preview: draft.link_preview.as_ref().map(LinkPreview::to_wire),
                },
            )),
        };
        let output = ClientCommand::decode(&command.encode_to_vec())
            .map_err(ClientError::from)
            .and_then(|command| self.run(command))
            .map_err(|error| explain_preview(error, draft))?;
        let sent = output
            .events
            .iter()
            .filter_map(|event| proto::AppEvent::decode(event.encode().as_slice()).ok())
            .find(|event| {
                matches!(
                    event.body,
                    Some(proto::app_event::Body::GroupMessageReceived(_))
                )
            });
        if let Some(sent) = &sent {
            self.record(self.observe(sent))?;
        }
        let message_id = sent
            .and_then(|event| match event.body {
                Some(proto::app_event::Body::GroupMessageReceived(sent)) => Some(sent.message_id),
                _ => None,
            })
            .ok_or(ClientError::NotAllowed(
                "that id was already used for an earlier message; choose a new one",
            ))?;
        if let Some(id) = id {
            self.note_group_send(id, &message_id)?;
        }
        self.want_group_lists(&persons)?;
        Ok(message_id)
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

    pub(super) fn change_group(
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
            }),
        )
    }

    /// The group, if this user is still a member and it is neither dissolved nor
    /// upgraded to another one.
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
            || is_upgraded(&state)
            || !state
                .member_identities
                .iter()
                .any(|identity| identity == me.as_slice())
        {
            return Err(GroupError::Inactive.into());
        }
        Ok(state)
    }

    /// A core group event as a host event. This device's own texts and
    /// reactions are settled without one.
    pub(super) fn read_group_event(&self, body: proto::app_event::Body) -> Reading {
        match group_event(body, &self.members()) {
            Some(body) => Reading::of(body),
            None => Reading::NOTHING,
        }
    }
}

fn check_size(others: usize) -> Result<(), GroupError> {
    if others >= MAX_GROUP_MEMBERS {
        return Err(GroupError::TooManyMembers {
            max: MAX_GROUP_MEMBERS,
        });
    }
    Ok(())
}

pub(super) fn group_event(body: proto::app_event::Body, members: &Members) -> Option<EventBody> {
    use proto::app_event::Body;
    if let Some(change) = group_change(&body, members).or_else(|| device_event(&body)) {
        return Some(change);
    }
    Some(match body {
        Body::GroupCreated(created) => EventBody::GroupCreated {
            group_id: hex::encode(&created.group_id),
            name: card::sanitize_name(&created.name),
            owner: member_hex(&created.owner_identity)?,
        },
        Body::GroupMessageReceived(received) => EventBody::GroupMessage {
            group_id: hex::encode(&received.group_id),
            from: members.other(&received.sender_identity, &received.sender_person_id)?,
            message_id: received.message_id,
            text: card::sanitize_message(&String::from_utf8_lossy(&received.body)),
            reply_to: Some(received.reply_to_message_id).filter(|id| !id.is_empty()),
            link_preview: received.link_preview.map(LinkPreview::from_wire),
            attachments: attachments(&received.attachments),
        },
        Body::GroupReactionReceived(reaction) => EventBody::GroupReaction {
            group_id: hex::encode(&reaction.group_id),
            from: members.other(&reaction.sender_identity, &reaction.sender_person_id)?,
            message_id: reaction.target_message_id,
            reaction: shown_reaction(&reaction.reaction),
        },
        Body::GroupDeliveryChanged(delivery) if delivery.delivered_count > 0 => {
            EventBody::GroupDelivered {
                group_id: hex::encode(&delivery.group_id),
                message_id: delivery.message_id,
                delivered: delivery.delivered_count,
                intended: delivery.intended_count,
            }
        }
        Body::GroupPolicyChanged(changed) => EventBody::GroupChanged {
            group_id: hex::encode(&changed.group_id),
            by: member_hex(&changed.actor_identity)?,
            person_id: shown_person(&changed.person_id),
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
        Body::GroupDeliveryChanged(_)
        | Body::GroupMessageEdited(_)
        | Body::GroupMessageDeleted(_)
        | Body::GroupMessagesRead(_)
        | Body::GroupTypingChanged(_)
        | Body::GroupCommitHeld(_)
        | Body::GroupDeviceNotAdded(_)
        | Body::DirectApplicationReceived(_)
        | Body::PersonDevicesChanged(_)
        | Body::DeviceJoinedPerson(_)
        | Body::DirectoryConflict(_)
        | Body::DeviceListWanted(_)
        | Body::DeviceMissedMessages(_)
        | Body::DeviceNoteReceived(_)
        | Body::LinkNoteReceived(_)
        | Body::JoinedLinkedPerson(_)
        | Body::MessagesMissed(_) => return None,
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
        Kind::Dissolved => GroupChange::Dissolved,
        Kind::MeshChanged | Kind::Unspecified => return None,
        Kind::DevicesChanged | Kind::DeviceRejected => return None,
    })
}

/// Hex of the member id of a root key, or `None` when the key does not parse.
pub(super) fn member_hex(identity: &[u8]) -> Option<String> {
    let key = SigningPublicKey::from_bytes(identity).ok()?;
    Some(hex::encode(MemberId::of(&key).as_bytes()))
}

pub(super) fn members_hex(identities: &[Vec<u8>]) -> Vec<String> {
    identities
        .iter()
        .filter_map(|identity| member_hex(identity))
        .collect()
}

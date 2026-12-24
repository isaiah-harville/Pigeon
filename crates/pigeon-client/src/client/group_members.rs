// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Who is in a group and who administers it.

use pigeon_core::{Error as CoreError, SigningPublicKey, wire_proto as proto};

use super::group::member_hex;
use super::{Client, ClientError, Contact, GroupError, Relationship};

impl Client {
    /// Invites a contact to the group. Once their client answers, the core
    /// adds them. Several invitations can wait at once, and inviting someone
    /// again asks them again. Someone who linked several devices joins with each
    /// one that has a chat with this device and is not in the group. While a change of this device's waits to be
    /// ordered, another is refused with [`GroupError::Busy`].
    pub fn add_group_member(
        &mut self,
        group_id: &str,
        member: &Contact,
    ) -> Result<(), ClientError> {
        let state = self.active_group(group_id)?;
        let mut identities = self.devices_to_invite(member)?;
        identities.retain(|identity| {
            let mut members = state.member_identities.iter();
            !members.any(|member| member == identity.as_slice())
        });
        if identities.is_empty() {
            return Err(GroupError::AlreadyMember(member.name.clone()).into());
        }
        for identity in identities {
            self.change_group(
                state.clone(),
                proto::GroupPolicyChangeKind::MemberAdded,
                identity.to_vec(),
                String::new(),
            )?;
        }
        Ok(())
    }

    /// Removes a member, or cancels an invitation they have not answered. The
    /// other devices of a contact who linked them go too, over the next changes.
    pub fn remove_group_member(
        &mut self,
        group_id: &str,
        member_id: &str,
    ) -> Result<(), ClientError> {
        self.change_member(
            group_id,
            member_id,
            proto::GroupPolicyChangeKind::MemberRemoved,
        )?;
        self.remove_linked_with(group_id, member_id)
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

    pub(super) fn change_member(
        &mut self,
        group_id: &str,
        member_id: &str,
        kind: proto::GroupPolicyChangeKind,
    ) -> Result<(), ClientError> {
        let state = self.active_group(group_id)?;
        let unknown = || GroupError::UnknownMember(member_id.to_owned());
        let is_subject = |identity: &Vec<u8>| member_hex(identity).as_deref() == Some(member_id);
        if let Some(subject) = state.member_identities.iter().find(|id| is_subject(id)) {
            let subject = subject.clone();
            return self.change_group(state, kind, subject, String::new());
        }
        let invited = self
            .snapshot()?
            .pairwise_contacts
            .into_iter()
            .map(|contact| contact.identity)
            .find(|identity| {
                kind == proto::GroupPolicyChangeKind::MemberRemoved && is_subject(identity)
            })
            .ok_or_else(unknown)?;
        self.change_group(state, kind, invited, String::new())
            .map_err(|error| match error {
                ClientError::Group(_) | ClientError::Core(CoreError::InvalidKey) => {
                    unknown().into()
                }
                error => error,
            })
    }

    /// The root key of a contact who can join a group: a mutual contact
    /// whose chat is open.
    pub(super) fn member_identity(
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
}

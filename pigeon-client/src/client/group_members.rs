// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Who is in a group and who administers it.

use pigeon_core::{wire_proto as proto, Error as CoreError, SigningPublicKey};

use super::group::member_hex;
use super::{Client, ClientError, Contact, GroupError, Relationship};

impl Client {
    /// Invites a contact to the group. Once their client answers, the core
    /// adds them. Several invitations can wait at once, and inviting someone
    /// again asks them again. While a change of this device's waits to be
    /// ordered, another is refused with [`GroupError::Busy`].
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

    /// Removes a member, or cancels an invitation they have not answered.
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

    fn change_member(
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
        // Someone invited but not added yet: removing them cancels that.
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

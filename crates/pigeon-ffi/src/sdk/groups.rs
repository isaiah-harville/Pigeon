// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Groups and invite links. Group, member, and request ids are hex. A change
//! lands on every member, this device included, when its `GroupChanged`
//! event arrives.

use std::sync::Arc;

use pigeon_client::group_relay;
use pigeon_client::tls::ClientConfig;
use pigeon_core::SigningPublicKey;

use super::{Group, Invite, InviteJoin, InviteMode, MessagingClient, MessagingError, find_contact};

#[uniffi::export]
impl MessagingClient {
    /// Starts a group of this user and the contacts `member_ids` on the group
    /// relay `relay_url`. Each member must be a contact whose chat has
    /// opened. The group forms once every member answered; its
    /// `GroupCreated` event names it.
    pub async fn create_group(
        &self,
        name: String,
        member_ids: Vec<String>,
        relay_url: String,
    ) -> Result<(), MessagingError> {
        let coordinator = coordinator_key(relay_url.clone(), self.tls.clone()).await?;
        self.change(|client| {
            let members = member_ids
                .iter()
                .map(|member_id| find_contact(client, member_id))
                .collect::<Result<Vec<_>, _>>()?;
            client.create_group(&name, &members, &relay_url, coordinator)
        })
    }

    /// Every group on this device, dissolved and left ones included.
    pub fn groups(&self) -> Result<Vec<Group>, MessagingError> {
        Ok(self
            .read(|client| client.groups())?
            .into_iter()
            .map(Into::into)
            .collect())
    }

    pub fn group(&self, group_id: String) -> Result<Group, MessagingError> {
        Ok(self.read(|client| client.group(&group_id))?.into())
    }

    /// Adds a contact. One addition at a time: a second before the first
    /// lands is refused as busy.
    pub fn add_group_member(
        &self,
        group_id: String,
        member_id: String,
    ) -> Result<(), MessagingError> {
        self.change(|client| {
            let contact = find_contact(client, &member_id)?;
            client.add_group_member(&group_id, &contact)
        })
    }

    pub fn remove_group_member(
        &self,
        group_id: String,
        member_id: String,
    ) -> Result<(), MessagingError> {
        self.change(|client| client.remove_group_member(&group_id, &member_id))
    }

    pub fn promote_group_admin(
        &self,
        group_id: String,
        member_id: String,
    ) -> Result<(), MessagingError> {
        self.change(|client| client.promote_group_admin(&group_id, &member_id))
    }

    pub fn demote_group_admin(
        &self,
        group_id: String,
        member_id: String,
    ) -> Result<(), MessagingError> {
        self.change(|client| client.demote_group_admin(&group_id, &member_id))
    }

    pub fn rename_group(&self, group_id: String, name: String) -> Result<(), MessagingError> {
        self.change(|client| client.rename_group(&group_id, &name))
    }

    /// Moves a group to `relay_url`, another address of the relay it is on.
    /// Owner only. A different relay is refused: use `recover_group`.
    pub async fn move_group(
        &self,
        group_id: String,
        relay_url: String,
    ) -> Result<(), MessagingError> {
        let coordinator = coordinator_key(relay_url.clone(), self.tls.clone()).await?;
        self.change(|client| client.move_group(&group_id, &relay_url, coordinator))
    }

    /// Moves a group to a different relay when the old one no longer orders
    /// its changes. Any admin can start it. It lands once more than half of
    /// the admins other than the owner agree, which their devices do on their
    /// own. It waits while the old relay cannot be reached at all.
    pub async fn recover_group(
        &self,
        group_id: String,
        relay_url: String,
    ) -> Result<(), MessagingError> {
        let coordinator = coordinator_key(relay_url.clone(), self.tls.clone()).await?;
        self.change(|client| client.recover_group(&group_id, &relay_url, coordinator))
    }

    /// Refuses the change the group waits at, because its device list is signed
    /// with a key your directory never had. The client drops the change with a
    /// security warning and the group goes on. If the change was good after all,
    /// the others go on without this device until one of them adds it again.
    /// `signer` is the one in `GroupHeld` or `HeldChange`; another one changes
    /// nothing.
    pub fn refuse_group_change(
        &self,
        group_id: String,
        signer: String,
    ) -> Result<(), MessagingError> {
        self.change(|client| client.refuse_group_change(&group_id, &signer))
    }

    /// Asks the other admins, through the group, to remove this user.
    pub fn leave_group(&self, group_id: String) -> Result<(), MessagingError> {
        self.change(|client| client.leave_group(&group_id))
    }

    /// Ends the group for every member. Admins only.
    pub fn dissolve_group(&self, group_id: String) -> Result<(), MessagingError> {
        self.change(|client| client.dissolve_group(&group_id))
    }

    /// Makes an invite link for a group this user administers, valid until
    /// `expires_at_ms` (Unix milliseconds, at most 30 days away). Share it as
    /// a link; it is too large for a QR code.
    pub fn create_invite(
        &self,
        group_id: String,
        mode: InviteMode,
        expires_at_ms: i64,
    ) -> Result<Invite, MessagingError> {
        Ok(self
            .change(|client| client.create_invite(&group_id, mode.into(), expires_at_ms))?
            .into())
    }

    /// The live invites this device made, with their requests to join.
    pub fn invites(&self) -> Result<Vec<Invite>, MessagingError> {
        Ok(self
            .read(|client| client.invites())?
            .into_iter()
            .map(Into::into)
            .collect())
    }

    pub fn revoke_invite(&self, link: String) -> Result<(), MessagingError> {
        self.change(|client| client.revoke_invite(&link))
    }

    /// Approves or declines a request to join through a private link.
    pub fn decide_request(
        &self,
        link: String,
        request_id: String,
        approve: bool,
    ) -> Result<(), MessagingError> {
        self.change(|client| client.decide_request(&link, &request_id, approve))
    }

    /// Asks to join the group a link is for. `joins` shows the answer; the
    /// group's `GroupCreated` event arrives once this device is in it.
    pub fn join(&self, link: String) -> Result<InviteJoin, MessagingError> {
        Ok(self.change(|client| client.join(&link))?.into())
    }

    /// This device's requests to join by link, oldest first.
    pub fn joins(&self) -> Result<Vec<InviteJoin>, MessagingError> {
        Ok(self
            .read(|client| client.joins())?
            .into_iter()
            .map(Into::into)
            .collect())
    }
}

/// Reads the relay coordinator's key on a thread of its own, so a host can
/// create a group whether or not the client is started.
pub(super) async fn coordinator_key(
    relay_url: String,
    tls: Arc<ClientConfig>,
) -> Result<SigningPublicKey, MessagingError> {
    let (answer, answered) = tokio::sync::oneshot::channel();
    std::thread::spawn(move || {
        let key = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|error| format!("could not start a runtime: {error}"))
            .and_then(|runtime| runtime.block_on(group_relay::coordinator_key(&relay_url, &tls)));
        let _ = answer.send(key);
    });
    answered
        .await
        .map_err(|_| "the coordinator key reader stopped".to_owned())
        .and_then(|key| key)
        .map_err(|message| MessagingError::Relay { message })
}

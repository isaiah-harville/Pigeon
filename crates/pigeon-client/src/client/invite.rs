// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Group invite links. An admin makes a link; anyone holding it can ask to
//! join without being a contact. The request is sealed to the invite's inbox
//! on the group relay, the admin's answer to the joiner's reply inbox there,
//! and the joiner joins from the group's Welcome drop. A public link is
//! answered by the admin's device without asking; a private one waits for
//! [`Client::decide_request`].
//!
//! A ticket carries ML-DSA-65 and ML-KEM-768 inbox keys, about 5.2 KB, so it
//! is shared as a link, never a QR code. The link is the app's:
//! `https://pigeonwire.app/group#ticket=<base64url ticket>`.

use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD as B64, URL_SAFE_NO_PAD};
use pigeon_core::{Error as CoreError, GroupInviteTicket, SigningPublicKey, wire_proto as proto};

use super::group::member_hex;
use super::group_relay::command_id;
use super::{Client, ClientError, Disposition, GroupError, InviteError, new_uuid, now_ms};
use crate::invite::{Inbox, Publish, Work};
use crate::route;

const LINK_PREFIX: &str = "https://pigeonwire.app/group#ticket=";
/// The app's `GroupInviteLink.maximumTicketBytes`.
const MAX_TICKET_BYTES: usize = 8 * 1024;
/// The core's longest invite lifetime.
const MAX_INVITE_DAYS: i64 = 30;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InviteMode {
    /// The admin's device approves every request while the group has room.
    Public,
    /// Each request waits for an admin's [`Client::decide_request`].
    Private,
}

/// Where a request to join stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InviteProgress {
    Pending,
    /// The admin approved; the group adds the joiner next.
    Approved,
    Declined,
    /// The link expired, or the group moved relay or coordinator since it
    /// was made.
    Expired,
    /// The group has no room for the joiner, or already has them.
    Full,
    Joined,
}

/// A live invite this device made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Invite {
    pub link: String,
    pub group_id: String,
    pub mode: InviteMode,
    pub expires_at_ms: i64,
    pub requests: Vec<JoinRequest>,
}

/// A request to join, as the admin sees it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JoinRequest {
    /// Hex. Pass it to [`Client::decide_request`].
    pub request_id: String,
    /// The requester's member id, hex. They are not a contact.
    pub member_id: String,
    pub progress: InviteProgress,
}

/// This device's own request to join a group by link.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InviteJoin {
    pub link: String,
    pub group_id: String,
    pub progress: InviteProgress,
}

impl Client {
    /// Makes an invite link for a group this user administers, valid until
    /// `expires_at_ms` (Unix milliseconds, at most 30 days away).
    pub fn create_invite(
        &mut self,
        group_id: &str,
        mode: InviteMode,
        expires_at_ms: i64,
    ) -> Result<Invite, ClientError> {
        let state = self.active_group(group_id)?;
        let created = self.execute_proto(
            format!("create-group-invite:{}", new_uuid()),
            proto::client_command::Body::CreateGroupInvite(proto::CreateGroupInvite {
                group_id: state.group_id,
                mode: match mode {
                    InviteMode::Public => proto::GroupInviteMode::Public,
                    InviteMode::Private => proto::GroupInviteMode::Private,
                } as i32,
                expires_at_ms,
                now_ms: now_ms(),
            }),
        );
        match created {
            Err(ClientError::Core(CoreError::MalformedBundle)) => {
                return Err(InviteError::InvalidExpiry {
                    max_days: MAX_INVITE_DAYS,
                }
                .into());
            }
            Err(ClientError::Core(CoreError::InvalidSignature)) => {
                return Err(GroupError::NotPermitted.into());
            }
            Err(ClientError::Core(CoreError::ResourceLimit(what))) => {
                return Err(InviteError::TooMany(what).into());
            }
            other => other?,
        }
        self.invites()?
            .into_iter()
            .rev()
            .find(|invite| invite.group_id == group_id)
            .ok_or(ClientError::Core(CoreError::Serialization))
    }

    /// The live invites this device made, oldest first, with the requests
    /// each has had.
    pub fn invites(&self) -> Result<Vec<Invite>, ClientError> {
        let snapshot = self.snapshot()?;
        let mut invites = Vec::new();
        for state in snapshot.group_invites {
            let ticket = GroupInviteTicket::decode(&state.ticket)?;
            invites.push(Invite {
                link: link(&state.ticket),
                group_id: hex::encode(ticket.group_id().as_bytes()),
                mode: match ticket.mode() {
                    pigeon_core::GroupInviteMode::Public => InviteMode::Public,
                    pigeon_core::GroupInviteMode::Private => InviteMode::Private,
                },
                expires_at_ms: ticket.expires_at_ms(),
                requests: state
                    .requests
                    .iter()
                    .filter_map(|request| {
                        Some(JoinRequest {
                            request_id: hex::encode(&request.request_id),
                            member_id: member_hex(&request.requester_identity)?,
                            progress: progress(request.progress)?,
                        })
                    })
                    .collect(),
            });
        }
        Ok(invites)
    }

    /// Stops serving a link: its inbox is no longer read, so a later request
    /// never reaches this device.
    pub fn revoke_invite(&mut self, link: &str) -> Result<(), ClientError> {
        let ticket = self.own_invite(link)?;
        self.execute_proto(
            format!("revoke-group-invite:{}", new_uuid()),
            proto::client_command::Body::RevokeGroupInvite(proto::RevokeGroupInvite {
                inbox_address: ticket.inbox_address().to_vec(),
            }),
        )
    }

    /// Approves or declines a request on one of this device's invites.
    pub fn decide_request(
        &mut self,
        link: &str,
        request_id: &str,
        approve: bool,
    ) -> Result<(), ClientError> {
        let ticket = self.own_invite(link)?;
        let request = self
            .invites()?
            .into_iter()
            .find(|invite| invite.link == self::link(&ticket.encode()))
            .and_then(|invite| {
                invite
                    .requests
                    .into_iter()
                    .find(|request| request.request_id == request_id)
            })
            .ok_or_else(|| InviteError::UnknownRequest(request_id.to_owned()))?;
        if request.progress != InviteProgress::Pending {
            return Err(InviteError::AlreadyDecided.into());
        }
        let decided = self.execute_proto(
            format!("decide-group-invite-request:{}", new_uuid()),
            proto::client_command::Body::DecideGroupInviteRequest(
                proto::DecideGroupInviteRequest {
                    inbox_address: ticket.inbox_address().to_vec(),
                    request_id: hex::decode(request_id)
                        .map_err(|_| InviteError::UnknownRequest(request_id.to_owned()))?,
                    approve,
                    now_ms: now_ms(),
                },
            ),
        );
        match decided {
            Err(ClientError::Core(CoreError::InvalidSignature)) => {
                Err(GroupError::NotPermitted.into())
            }
            other => other,
        }
    }

    /// Asks to join the group a link is for. The request travels sealed to
    /// the link's inbox; [`Client::joins`] shows the answer, and the group's
    /// `GroupCreated` event arrives once this device is in it.
    pub fn join(&mut self, link: &str) -> Result<InviteJoin, ClientError> {
        let ticket = parse_link(link)?;
        let now = now_ms();
        if now >= ticket.expires_at_ms() {
            return Err(InviteError::Expired.into());
        }
        let group_id = hex::encode(ticket.group_id().as_bytes());
        if self
            .groups()?
            .iter()
            .any(|group| group.group_id == group_id && group.dissolved)
            || self.active_group(&group_id).is_ok()
        {
            return Err(InviteError::AlreadyMember.into());
        }
        let link = self::link(&ticket.encode());
        if self.joins()?.iter().any(|join| {
            join.link == link
                && matches!(
                    join.progress,
                    InviteProgress::Pending | InviteProgress::Approved
                )
        }) {
            return Err(InviteError::AlreadyAsked.into());
        }
        let started = self.execute_proto(
            format!("start-group-invite-join:{}", new_uuid()),
            proto::client_command::Body::StartGroupInviteJoin(proto::StartGroupInviteJoin {
                ticket: ticket.encode(),
                now_ms: now,
            }),
        );
        match started {
            Err(ClientError::Core(CoreError::ResourceLimit(what))) => {
                return Err(InviteError::TooMany(what).into());
            }
            other => other?,
        }
        Ok(InviteJoin {
            link,
            group_id,
            progress: InviteProgress::Pending,
        })
    }

    /// This device's requests to join by link, oldest first. A finished one
    /// stays listed until the next [`Client::join`], or until another request
    /// or an invite of this device's expires.
    pub fn joins(&self) -> Result<Vec<InviteJoin>, ClientError> {
        let mut joins = Vec::new();
        for state in self.snapshot()?.group_invite_joins {
            let ticket = GroupInviteTicket::decode(&state.ticket)?;
            if let Some(progress) = progress(state.progress) {
                joins.push(InviteJoin {
                    link: link(&state.ticket),
                    group_id: hex::encode(ticket.group_id().as_bytes()),
                    progress,
                });
            }
        }
        Ok(joins)
    }

    /// The inboxes to read and the envelopes to publish, from the snapshot.
    /// Whatever expired is dropped first, so its inbox is not read.
    pub(crate) fn invite_work(&mut self) -> Result<Work, ClientError> {
        self.expire_invites()?;
        let snapshot = self.snapshot()?;
        let mut inboxes = Vec::new();
        for state in &snapshot.group_invites {
            let ticket = GroupInviteTicket::decode(&state.ticket)?;
            inboxes.extend(Inbox::new(ticket.relay_url(), ticket.inbox_address()));
        }
        for state in &snapshot.group_invite_joins {
            if is_waiting(state) {
                let ticket = GroupInviteTicket::decode(&state.ticket)?;
                if let Ok(key) = SigningPublicKey::from_bytes(&state.reply_address) {
                    inboxes.extend(Inbox::new(ticket.relay_url(), key));
                }
            }
        }
        let publishes = snapshot
            .pending_outbound
            .into_iter()
            .filter_map(|item| match route::route(&item) {
                Ok(route::Action::InvitePublish {
                    relay_url,
                    address,
                    ciphertext,
                }) => Publish::new(item.item_id, &relay_url, address, B64.encode(ciphertext)),
                _ => None,
            })
            .collect();
        Ok(Work { inboxes, publishes })
    }

    /// Drops this device's expired invites, and ends its requests to join
    /// whose link expired. Asked of the core only when there is one, because
    /// asking also drops the finished requests a host may still be showing.
    pub(super) fn expire_invites(&mut self) -> Result<(), ClientError> {
        let snapshot = self.snapshot()?;
        let now = now_ms();
        let invites = snapshot.group_invites.iter().map(|state| &state.ticket);
        let waiting = snapshot.group_invite_joins.iter();
        let waiting = waiting.filter(|state| is_waiting(state));
        for ticket in invites.chain(waiting.map(|state| &state.ticket)) {
            if GroupInviteTicket::decode(ticket)?.expires_at_ms() <= now {
                return self.execute_proto(
                    format!("refresh-group-invites:{}", new_uuid()),
                    proto::client_command::Body::RefreshGroupInvites(proto::RefreshGroupInvites {
                        now_ms: now,
                    }),
                );
            }
        }
        Ok(())
    }

    /// Signs an invite or reply inbox's relay challenge inside the core.
    pub(crate) fn sign_invite_challenge(
        &self,
        inbox: &SigningPublicKey,
        nonce: &[u8; 32],
    ) -> Result<pigeon_core::Signature, ClientError> {
        Ok(self
            .core
            .sign_group_invite_mailbox_challenge(inbox.as_slice(), nonce)?)
    }

    /// Applies one envelope from an invite or reply inbox. The core accepts
    /// or durably rejects it, or has applied it before; any of those lets
    /// the relay delete it. A local failure keeps it for redelivery.
    pub(crate) fn apply_invite_envelope(
        &mut self,
        inbox: &SigningPublicKey,
        ciphertext: Vec<u8>,
        request_id: &str,
    ) -> Disposition {
        let issuer = self.snapshot().is_ok_and(|snapshot| {
            snapshot.group_invites.iter().any(|state| {
                GroupInviteTicket::decode(&state.ticket)
                    .is_ok_and(|ticket| ticket.inbox_address() == *inbox)
            })
        });
        let body = if issuer {
            proto::client_command::Body::ApplyGroupInviteInboxEnvelope(
                proto::ApplyGroupInviteInboxEnvelope {
                    inbox_address: inbox.to_vec(),
                    ciphertext,
                    now_ms: now_ms(),
                },
            )
        } else {
            proto::client_command::Body::ApplyGroupInviteReply(proto::ApplyGroupInviteReply {
                reply_address: inbox.to_vec(),
                ciphertext,
                now_ms: now_ms(),
            })
        };
        match self.execute_proto(command_id("group-invite-envelope", request_id), body) {
            Ok(()) => Disposition::Consumed,
            Err(_) => Disposition::Retry,
        }
    }

    /// The relay stored an invite envelope; the core forgets it.
    pub(crate) fn invite_delivered(&mut self, item_id: &str) -> Result<(), ClientError> {
        self.forget_outbound(item_id)
    }

    /// The ticket of one of this device's live invites.
    fn own_invite(&self, link: &str) -> Result<GroupInviteTicket, ClientError> {
        let ticket = parse_link(link)?;
        let live = self
            .snapshot()?
            .group_invites
            .iter()
            .any(|state| state.ticket == ticket.encode());
        if live {
            Ok(ticket)
        } else {
            Err(InviteError::UnknownInvite.into())
        }
    }
}

/// The share link for an encoded ticket.
fn link(ticket: &[u8]) -> String {
    format!("{LINK_PREFIX}{}", URL_SAFE_NO_PAD.encode(ticket))
}

/// The ticket in a share link, as the app's `GroupInviteLink` reads it:
/// surrounding whitespace is ignored, and the ticket must be canonical
/// unpadded base64url of a well-formed ticket.
pub(crate) fn parse_link(text: &str) -> Result<GroupInviteTicket, InviteError> {
    let encoded = text
        .trim()
        .strip_prefix(LINK_PREFIX)
        .filter(|encoded| encoded.len() <= MAX_TICKET_BYTES.div_ceil(3) * 4)
        .ok_or(InviteError::InvalidLink)?;
    let bytes = URL_SAFE_NO_PAD
        .decode(encoded)
        .map_err(|_| InviteError::InvalidLink)?;
    if bytes.len() > MAX_TICKET_BYTES || URL_SAFE_NO_PAD.encode(&bytes) != encoded {
        return Err(InviteError::InvalidLink);
    }
    GroupInviteTicket::decode(&bytes).map_err(|_| InviteError::InvalidLink)
}

fn is_waiting(join: &proto::GroupInviteJoinState) -> bool {
    matches!(
        progress(join.progress),
        Some(InviteProgress::Pending | InviteProgress::Approved)
    )
}

fn progress(value: i32) -> Option<InviteProgress> {
    use proto::GroupInviteProgress as Progress;
    Some(match Progress::try_from(value).ok()? {
        Progress::Pending => InviteProgress::Pending,
        Progress::Approved => InviteProgress::Approved,
        Progress::Rejected => InviteProgress::Declined,
        Progress::Expired => InviteProgress::Expired,
        Progress::Full => InviteProgress::Full,
        Progress::Joined => InviteProgress::Joined,
        Progress::Unspecified => return None,
    })
}

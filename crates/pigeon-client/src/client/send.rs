// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

use std::collections::HashMap;

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine as _;
use pigeon_core::{wire_proto as proto, Error as CoreError, MemberId};
use pigeon_mesh::{EnvelopeType, MeshPacket, SessionEnvelope};

use super::content::{explain_preview, quote};
use super::{new_uuid, now_ms, Client, ClientError, Contact, Deposit, Draft, Relationship};
use crate::attachment::Attachment;
use crate::event::LinkPreview;
use crate::route;

pub(super) enum Attempt {
    First,
    /// History already has the message if it keeps it. One it left out, such
    /// as a message sent while the chat was ephemeral, stays out.
    Again {
        command_id: String,
    },
}

impl Client {
    /// Queues a text and returns its message id, which `Sent` and
    /// `Delivered` events name later. The host records the text itself.
    pub fn send_text(&mut self, contact: &Contact, text: &str) -> Result<String, ClientError> {
        self.send_message(contact, &text.into(), None, None)
    }

    /// Queues a message and returns its message id. `reply_quote` is the text
    /// it answers, which is cut to one line of 80 characters. A message
    /// request carries no attachments: the recipient has not agreed to fetch
    /// from this sender.
    ///
    /// `id`, a UUID, becomes the message id. A host that records it with the
    /// text before calling can call again with the same `id` after a crash:
    /// the message is queued once, whatever text the second call carries. The
    /// letter case of `id` makes no difference to that, and events name it as
    /// the first call gave it.
    pub fn send_message(
        &mut self,
        contact: &Contact,
        draft: &Draft,
        reply_quote: Option<&str>,
        id: Option<&str>,
    ) -> Result<String, ClientError> {
        let current = self
            .find_by_member(&contact.member()?)
            .cloned()
            .ok_or_else(|| ClientError::UnknownContact(contact.name.clone()))?;
        let id = message_id(id)?;
        let attempt = Attempt::First;
        self.send_as(&current, draft, reply_quote, &id, attempt, now_ms())?;
        Ok(id)
    }

    /// Sends `draft` as message `id`.
    pub(super) fn send_as(
        &mut self,
        current: &Contact,
        draft: &Draft,
        reply_quote: Option<&str>,
        id: &str,
        attempt: Attempt,
        sent_at_ms: i64,
    ) -> Result<(), ClientError> {
        if current.relationship == Relationship::IncomingRequest {
            return Err(ClientError::NotAllowed(
                "accept this message request before replying (`accept <name>`)",
            ));
        }
        let text = message_body(
            &draft.text,
            pigeon_core::MAX_DIRECT_MESSAGE_BYTES,
            !draft.attachments.is_empty(),
        )?;
        let recipient = current.member()?;
        let sender_contact_card = if current.relationship == Relationship::OutgoingRequest {
            if !draft.attachments.is_empty() {
                return Err(ClientError::NotAllowed(
                    "attachments can be sent once they accept your message request",
                ));
            }
            self.card()?
        } else {
            Vec::new()
        };
        let introduced = current.relationship == Relationship::OutgoingRequest
            && self.introduction_sent(current)?;
        let (command_id, record) = match attempt {
            Attempt::First => (retry_key(id), true),
            Attempt::Again { command_id } => (command_id, false),
        };
        let body =
            proto::client_command::Body::SendDirectApplication(proto::SendDirectApplication {
                recipient_member_id: recipient.as_bytes().to_vec(),
                application: Some(proto::DirectApplication {
                    application_id: id.to_owned(),
                    body: Some(proto::direct_application::Body::Message(
                        proto::DirectMessage {
                            text: text.to_owned(),
                            reply_snippet: reply_quote.and_then(quote).unwrap_or_default(),
                            sender_timestamp_ms: sent_at_ms,
                            attachments: pointers(&draft.attachments),
                            link_preview: draft.link_preview.as_ref().map(LinkPreview::to_wire),
                        },
                    )),
                }),
                sender_contact_card,
            });
        let sent = if record {
            self.execute_recorded(command_id, body)
        } else {
            self.execute_proto(command_id, body)
        };
        match sent {
            // Asked of the core, not refused up front, so that sending the
            // introduction again under its own id still answers with it.
            Err(ClientError::Core(CoreError::InvalidSignature)) if introduced => {
                Err(ClientError::NotAllowed(
                    "you sent an introduction; you can send more after they accept",
                ))
            }
            other => other.map_err(|error| explain_preview(error, draft)),
        }
    }

    fn introduction_sent(&self, contact: &Contact) -> Result<bool, ClientError> {
        let member_id = contact.member()?;
        Ok(self
            .snapshot()?
            .pairwise_contacts
            .iter()
            .any(|state| state.member_id == member_id.as_bytes() && state.introduction_sent))
    }

    /// Everything the core still wants deposited on a relay mailbox, as
    /// [`route::pairwise_deliveries`] decides, that no relay has stored yet.
    /// Re-derived from the durable snapshot each time, so a crash or a lost
    /// receipt simply means the item is deposited again (the recipient
    /// deduplicates). An item with no relay stays pending.
    ///
    /// An item for a contact whose card lists several relays yields one
    /// deposit per relay, so one relay being down does not hold the message.
    /// The first relay to store it retires the item. When this user prefers
    /// one of them, its deposit comes first and the rest are fallbacks.
    pub fn pending_deposits(&self) -> Result<Vec<Deposit>, ClientError> {
        let snapshot = self.snapshot()?;
        let contacts: Vec<_> = snapshot
            .pairwise_contacts
            .iter()
            .map(|state| route::PairwiseContact {
                mailbox_address: state.mailbox_address.clone(),
                opened: !state.identity.is_empty(),
                card_relays: MemberId::from_bytes(&state.member_id)
                    .ok()
                    .and_then(|member| self.find_by_member(&member))
                    .map(|contact| contact.relays.clone())
                    .unwrap_or_default(),
            })
            .collect();
        let preferred: HashMap<_, _> = snapshot
            .pairwise_contacts
            .iter()
            .filter_map(|state| {
                let member = MemberId::from_bytes(&state.member_id).ok()?;
                let relay = self.find_by_member(&member)?.preferred_relay.clone()?;
                Some((state.mailbox_address.clone(), relay))
            })
            .collect();
        let pending: Vec<_> = snapshot
            .pending_outbound
            .into_iter()
            .filter(|item| !self.is_stored(&item.item_id))
            .collect();
        let deliveries: HashMap<_, _> = pending
            .iter()
            .map(|item| (item.item_id.clone(), item.delivery()))
            .collect();
        Ok(route::pairwise_deliveries(&pending, &contacts)
            .into_iter()
            .flat_map(|delivery| {
                let recipient = delivery.pairwise.recipient;
                let request_id = route::relay_request_id(&recipient, &delivery.pairwise.payload);
                let envelope = SessionEnvelope::anonymous(
                    EnvelopeType::Pairwise,
                    recipient.to_vec(),
                    delivery.pairwise.payload,
                );
                let packet = MeshPacket::for_relay(envelope.encode());
                let frame = B64.encode(packet.encode());
                let item_id = delivery.item_id;
                let carried = deliveries.get(&item_id).copied().unwrap_or_default();
                let mut relays = delivery.relays;
                let preferred = preferred
                    .get(recipient.as_slice())
                    .and_then(|url| relays.iter().position(|relay| relay == url));
                if let Some(index) = preferred {
                    relays[..=index].rotate_right(1);
                }
                let has_preferred = preferred.is_some();
                relays
                    .into_iter()
                    .enumerate()
                    .map(move |(place, relay_url)| Deposit {
                        fallback: has_preferred && place > 0,
                        item_id: item_id.clone(),
                        request_id: request_id.clone(),
                        relay_url,
                        recipient,
                        frame: frame.clone(),
                        delivery: carried,
                    })
            })
            .collect())
    }

    /// Records the relay's durable-storage receipt for an outbound item, or
    /// that a live item was sent once or could not be. The host learns it
    /// from a `Sent` event; the core forgets the item only when the host
    /// acknowledges that event.
    pub fn deposit_confirmed(&mut self, item_id: &str) {
        self.mark_stored(item_id, item_id.to_owned());
    }
}

/// The id a host chose for what it sends, or a fresh one.
pub(super) fn message_id(chosen: Option<&str>) -> Result<String, ClientError> {
    match chosen {
        None => Ok(new_uuid()),
        Some(id) if is_uuid(id) => Ok(id.to_owned()),
        Some(id) => Err(ClientError::InvalidMessageId(id.to_owned())),
    }
}

/// What a send under `id` is recognized by when it is repeated. Hosts write
/// UUIDs in either letter case, so the case does not count here; the message
/// itself carries the id as the host first gave it.
pub(super) fn retry_key(id: &str) -> String {
    id.to_ascii_uppercase()
}

fn is_uuid(id: &str) -> bool {
    id.len() == 36
        && id.bytes().enumerate().all(|(index, byte)| match index {
            8 | 13 | 18 | 23 => byte == b'-',
            _ => byte.is_ascii_hexdigit(),
        })
}

/// `text` trimmed, refused when over half of `max_bytes`, which leaves the
/// core room for its own encoding, or when empty with no attachment.
pub(super) fn message_body(
    text: &str,
    max_bytes: usize,
    has_attachments: bool,
) -> Result<&str, ClientError> {
    let text = text.trim();
    if text.is_empty() && !has_attachments {
        return Err(ClientError::NotAllowed("message is empty"));
    }
    if text.len() > max_bytes / 2 {
        return Err(ClientError::NotAllowed("message is too long"));
    }
    Ok(text)
}

pub(super) fn pointers(attachments: &[Attachment]) -> Vec<proto::AttachmentPointer> {
    attachments
        .iter()
        .map(|attachment| attachment.pointer().to_proto())
        .collect()
}

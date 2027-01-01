// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

use std::collections::{HashMap, HashSet};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use pigeon_core::{Error as CoreError, ItemCopy, MemberId, Person, PersonId, wire_proto as proto};
use pigeon_mesh::{EnvelopeType, MeshPacket, SessionEnvelope};

use super::content::{explain_preview, quote};
use super::recipient::Target;
use super::{Client, ClientError, Deposit, Draft, Recipient, Relationship, new_uuid, now_ms};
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
    pub fn send_text(&mut self, to: &impl Recipient, text: &str) -> Result<String, ClientError> {
        self.send_message(to, &text.into(), None, None)
    }

    /// Queues a message and returns its message id. `reply_quote` is the text
    /// it answers, which is cut to one line of 80 characters. A message
    /// request carries no attachments: the recipient has not agreed to fetch
    /// from this sender.
    ///
    /// Someone with an account gets it on every device they have, and this
    /// user's other devices get a copy, which they read as an `OwnDevice`
    /// event. A device that does not take its copies holds up nobody else.
    ///
    /// `id`, a UUID, becomes the message id. A host that records it with the
    /// text before calling can call again with the same `id` after a crash:
    /// the message is queued once, whatever text the second call carries. The
    /// letter case of `id` makes no difference to that, and events name it as
    /// the first call gave it.
    pub fn send_message(
        &mut self,
        to: &impl Recipient,
        draft: &Draft,
        reply_quote: Option<&str>,
        id: Option<&str>,
    ) -> Result<String, ClientError> {
        let target = self.target(to)?;
        let id = message_id(id)?;
        let attempt = Attempt::First;
        self.send_as(&target, draft, reply_quote, &id, attempt, now_ms())?;
        Ok(id)
    }

    /// Sends `draft` as message `id`.
    pub(super) fn send_as(
        &mut self,
        target: &Target,
        draft: &Draft,
        reply_quote: Option<&str>,
        id: &str,
        attempt: Attempt,
        sent_at_ms: i64,
    ) -> Result<(), ClientError> {
        if target.relationship == Relationship::IncomingRequest {
            return Err(ClientError::NotAllowed(
                "accept this message request before replying (`accept <name>`)",
            ));
        }
        let text = message_body(
            &draft.text,
            pigeon_core::MAX_DIRECT_MESSAGE_BYTES,
            !draft.attachments.is_empty(),
        )?;
        let sender_contact_card = if target.relationship == Relationship::OutgoingRequest {
            if !draft.attachments.is_empty() {
                return Err(ClientError::NotAllowed(
                    "attachments can be sent once they accept your message request",
                ));
            }
            self.card()?
        } else {
            self.introduction(&target.to)?
        };
        let introduced = target.relationship == Relationship::OutgoingRequest
            && self.introduction_sent(&target.to)?;
        let (command_id, record) = match attempt {
            Attempt::First => (retry_key(id), true),
            Attempt::Again { command_id } => (command_id, false),
        };
        let application = proto::DirectApplication {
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
        };
        let body = self.direct_command(&target.to, application, sender_contact_card)?;
        let sent = if record {
            self.execute_recorded(command_id, body)
        } else {
            self.execute_proto(command_id, body)
        };
        match sent {
            Err(ClientError::Core(CoreError::InvalidSignature)) if introduced => {
                Err(ClientError::NotAllowed(
                    "you sent an introduction; you can send more after they accept",
                ))
            }
            other => other.map_err(|error| explain_preview(error, draft)),
        }?;
        self.want_lists(&target.to)
    }

    /// This user's card for a person, whose devices the core gives it to until
    /// each has written back. A contact who has no account knows the user, but may
    /// not know that this device is theirs, if another one linked it.
    fn introduction(&self, to: &PersonId) -> Result<Vec<u8>, ClientError> {
        match to {
            PersonId::Account(_) => self.card(),
            PersonId::Device(_) if self.core.own_account()?.is_some_and(|own| own.is_linked()) => {
                self.card()
            }
            PersonId::Device(_) => Ok(Vec::new()),
        }
    }

    fn introduction_sent(&self, to: &PersonId) -> Result<bool, ClientError> {
        let PersonId::Device(member_id) = to else {
            return Ok(false);
        };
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
    /// one of them, its deposit comes first and the rest are fallbacks. A
    /// device that has not written yet is reached on the relays its person's
    /// device list gives.
    pub fn pending_deposits(&self) -> Result<Vec<Deposit>, ClientError> {
        let snapshot = self.snapshot()?;
        let mut persons = HashMap::new();
        let contacts: Vec<_> = snapshot
            .pairwise_contacts
            .iter()
            .map(|state| route::PairwiseContact {
                mailbox_address: state.mailbox_address.clone(),
                opened: !state.identity.is_empty(),
                card_relays: self.relays_of(state, &mut persons),
            })
            .collect();
        let own_mailboxes = self.own_mailboxes(&snapshot)?;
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
                let to_own_device = own_mailboxes.contains(recipient.as_slice());
                let at_once = self.tells_of_link(&item_id);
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
                        to_own_device,
                        at_once,
                    })
            })
            .collect())
    }

    /// Whether something for the user's other devices waits for a relay. The hub
    /// holds copies back for a while, so a host keeps running until this is false
    /// if the system lets it.
    pub fn has_copies_to_send(&self) -> Result<bool, ClientError> {
        let snapshot = self.snapshot()?;
        let own = self.own_mailboxes(&snapshot)?;
        let mut waiting = snapshot.pending_outbound.iter();
        Ok(!own.is_empty()
            && waiting.any(|item| {
                item.kind() == proto::OutboundKind::Pairwise
                    && own.contains(&item.destination)
                    && !self.is_stored(&item.item_id)
            }))
    }

    /// The mailboxes of this user's other devices.
    fn own_mailboxes(
        &self,
        snapshot: &proto::ClientSnapshot,
    ) -> Result<HashSet<Vec<u8>>, ClientError> {
        let person = match self.core.own_account()? {
            Some(own) => self.core.person(&own.person_id())?,
            None => None,
        };
        let devices = person.map_or_else(Vec::new, |person| person.effective_devices());
        let contacts = snapshot.pairwise_contacts.iter();
        Ok(contacts
            .filter(|state| {
                MemberId::from_bytes(&state.member_id).is_ok_and(|member| devices.contains(&member))
            })
            .map(|state| state.mailbox_address.clone())
            .collect())
    }

    /// The relays a device reads: those its own cards named, or else those on
    /// its person's device list, which `persons` keeps between calls.
    fn relays_of(
        &self,
        state: &proto::PairwiseContactState,
        persons: &mut HashMap<Vec<u8>, Option<Person>>,
    ) -> Vec<String> {
        let Ok(member) = MemberId::from_bytes(&state.member_id) else {
            return Vec::new();
        };
        if let Some(contact) = self.find_by_member(&member) {
            return contact.relays.clone();
        }
        let key = hex::encode(member.as_bytes());
        if let Some(relays) = self.directory.own_device_relays.get(&key) {
            return relays.clone();
        }
        let Ok(person) = <[u8; 32]>::try_from(state.person_id.as_slice()) else {
            return Vec::new();
        };
        persons
            .entry(state.person_id.clone())
            .or_insert_with(|| {
                let person = self.core.person(&PersonId::Account(person));
                person.ok().flatten()
            })
            .as_ref()
            .and_then(|person| person.list()?.card_of(&member))
            .map(|card| card.relay_urls().to_vec())
            .unwrap_or_default()
    }

    /// Records the relay's durable-storage receipt for an outbound item, or
    /// that a live item was sent once or could not be. The host learns it
    /// from a `Sent` event; the core forgets the item only when the host
    /// acknowledges that event.
    pub fn deposit_confirmed(&mut self, item_id: &str) {
        let message_id = ItemCopy::of(item_id).message_id.to_owned();
        self.mark_stored(item_id, message_id);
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

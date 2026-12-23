// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! The event stream: core events and relay receipts become host [`Event`]s,
//! and the core forgets each one only after the host acknowledges it.

use pigeon_core::{wire_proto as proto, AttachmentPointer, ClientCommand, MemberId};
use sha2::{Digest, Sha256};

use super::content::{quote, received_content};
use super::relays::CardUpdate;
use super::{
    derived_uuid, new_uuid, now_ms, Client, ClientError, Contact, Relationship, TrustLevel,
};
use crate::attachment::Attachment;
use crate::card;
use crate::event::{ContactRef, Event, EventBody, LinkPreview};

/// Prefix of the ids of `Sent` events.
const SENT_EVENT: &str = "sent:";

/// An outbound item a relay stored, and the message id its `Sent` event names.
pub(super) struct Stored {
    /// Names the item and its ciphertext, so the event for a message sent
    /// again is not taken for a repeat of the first one.
    event_id: String,
    item_id: String,
    message_id: String,
}

/// What one core event means: something for the host, a delivery receipt
/// owed to the sender once it is recorded, or neither.
pub(super) struct Reading {
    body: Option<EventBody>,
    receipt: Option<(MemberId, String)>,
}

impl Reading {
    pub(super) const NOTHING: Self = Self {
        body: None,
        receipt: None,
    };

    pub(super) fn of(body: EventBody) -> Self {
        Self {
            body: Some(body),
            receipt: None,
        }
    }
}

impl Client {
    /// The oldest event the host has not acknowledged, or `None`. It is
    /// returned again, with the same id, until [`Client::ack`] is called,
    /// including after the client is reopened from its vault. Core events
    /// with nothing for a host (an older app's settings, a sender that
    /// cannot be identified) are settled here without reaching the host.
    pub fn next_event(&mut self) -> Result<Option<Event>, ClientError> {
        if let Some(change) = self.directory.key_changes.first() {
            return Ok(Some(Event {
                id: change.event_id.clone(),
                body: EventBody::DirectoryKeyChanged {
                    directory: change.directory.clone(),
                    account: change.account.clone(),
                    previous: change.previous.clone(),
                    current: change.current.clone(),
                },
            }));
        }
        for event in self.snapshot()?.pending_events {
            let id = event.event_id.clone();
            if self.acked.contains(&id) {
                self.settle(&id, None)?;
                continue;
            }
            let observed = self.observe(&event);
            let reading = self.read(event)?;
            self.record(observed)?;
            match reading.body {
                Some(body) => return Ok(Some(Event { id, body })),
                None => self.settle(&id, reading.receipt)?,
            }
        }
        Ok(self.stored.first().map(|stored| Event {
            id: stored.event_id.clone(),
            body: EventBody::Sent {
                message_id: stored.message_id.clone(),
            },
        }))
    }

    /// Records that the host has durably handled event `id`. The client then
    /// sends the sender's delivery receipt, if one is owed, and tells the
    /// core to forget the event. Acknowledging an id that is not pending, such
    /// as one already acknowledged in this run or an earlier one, does nothing.
    pub fn ack(&mut self, id: &str) -> Result<(), ClientError> {
        if self.acked.contains(id) {
            return Ok(());
        }
        if self.forget_key_change(id)? {
            return Ok(());
        }
        if let Some(index) = self.stored.iter().position(|stored| stored.event_id == id) {
            let item_id = self.stored[index].item_id.clone();
            self.forget_outbound(&item_id)?;
            self.stored.remove(index);
            return Ok(());
        }
        let snapshot = self.snapshot()?;
        let pending = snapshot
            .pending_events
            .into_iter()
            .find(|event| event.event_id == id);
        let Some(event) = pending else {
            return Ok(());
        };
        let reading = self.read(event.clone())?;
        self.settle(id, reading.receipt)?;
        self.schedule_group_receipt(&event, &snapshot.groups);
        Ok(())
    }

    /// Marks an outbound item as stored by its relay. It stays pending in the
    /// core, but is not deposited again, until the host acknowledges the
    /// `Sent` event for it; a crash before that deposits it again. Another
    /// relay's receipt for an item whose `Sent` event was already
    /// acknowledged is ignored, so the host is not handed it again.
    pub(super) fn mark_stored(&mut self, item_id: &str, message_id: String) {
        if self.is_stored(item_id) {
            return;
        }
        let pending = self.snapshot().ok().and_then(|snapshot| {
            snapshot
                .pending_outbound
                .into_iter()
                .find(|item| item.item_id == item_id)
        });
        if let Some(item) = pending {
            let ciphertext = Sha256::digest(&item.payload);
            self.stored.push(Stored {
                event_id: format!("{SENT_EVENT}{item_id}:{}", hex::encode(&ciphertext[..8])),
                item_id: item_id.to_owned(),
                message_id,
            });
        }
    }

    pub(super) fn is_stored(&self, item_id: &str) -> bool {
        self.stored.iter().any(|stored| stored.item_id == item_id)
    }

    /// Settles, without a receipt, every pending event `member` sent.
    pub(super) fn settle_events_from(&mut self, member: &MemberId) -> Result<(), ClientError> {
        for event in self.snapshot()?.pending_events {
            if let Some(proto::app_event::Body::DirectApplicationReceived(received)) = &event.body {
                if received.sender_member_id == member.as_bytes() {
                    self.settle(&event.event_id, None)?;
                }
            }
        }
        Ok(())
    }

    pub(super) fn forget_outbound(&mut self, item_id: &str) -> Result<(), ClientError> {
        self.execute_proto(
            format!("ack-outbound:{}", new_uuid()),
            proto::client_command::Body::AcknowledgeEffects(proto::AcknowledgeEffects {
                outbound_item_ids: vec![item_id.to_owned()],
                event_ids: Vec::new(),
            }),
        )
    }

    /// Sends the receipt, if one is owed to a contact the core still holds,
    /// and acknowledges the core event. The receipt's command id derives from
    /// the event id, so a retry after a crash between the two is absorbed by
    /// the core instead of repeated. Each acknowledgement is its own command,
    /// because a peer can send one application id twice and bring back an
    /// event id already acknowledged.
    fn settle(&mut self, id: &str, receipt: Option<(MemberId, String)>) -> Result<(), ClientError> {
        if let Some((member, message_id)) = receipt {
            if self.core_relationship(&member)?.is_some() {
                let receipt_id = derived_uuid(format!("receipt:{id}").as_bytes());
                self.execute(ClientCommand::send_direct_acknowledgement(
                    receipt_id, member, message_id,
                )?)?;
            }
        }
        self.execute_proto(
            format!("ack-event:{}", new_uuid()),
            proto::client_command::Body::AcknowledgeEffects(proto::AcknowledgeEffects {
                outbound_item_ids: Vec::new(),
                event_ids: vec![id.to_owned()],
            }),
        )?;
        self.acked.insert(id.to_owned());
        Ok(())
    }

    /// Reads one core event against the directory. A first message from
    /// someone new adds them as a message request, and an acceptance turns
    /// an outgoing request into a contact; the directory is sealed before
    /// the event is returned, so the host never sees a contact the directory
    /// could lose. Reading the same event again changes nothing more.
    fn read(&mut self, event: proto::AppEvent) -> Result<Reading, ClientError> {
        let received = match event.body {
            Some(proto::app_event::Body::DirectApplicationReceived(received)) => received,
            Some(group_event) => return Ok(self.read_group_event(group_event)),
            None => return Ok(Reading::NOTHING),
        };
        let Ok(sender) = MemberId::from_bytes(&received.sender_member_id) else {
            return Ok(Reading::NOTHING);
        };
        let Some(contact) = self.sender_contact(&sender, &received.sender_contact_card)? else {
            return Ok(Reading::NOTHING);
        };
        let Some(application) = received.application else {
            return Ok(Reading::NOTHING);
        };
        let id = application.application_id;
        let from = ContactRef {
            member_id: contact.member_id.clone(),
            name: contact.name.clone(),
        };
        let owed = |body| Reading {
            body,
            receipt: Some((sender, id.clone())),
        };
        use proto::direct_application::Body;
        Ok(match application.body {
            Some(Body::Message(message)) => {
                // The core takes a message from the peer as acceptance.
                self.promote_outgoing_request(&contact)?;
                owed(Some(EventBody::Message {
                    from,
                    message_id: id.clone(),
                    text: card::sanitize_message(&message.text),
                    request: contact.relationship == Relationship::IncomingRequest,
                    sent_at_ms: message.sender_timestamp_ms.min(now_ms()),
                    reply_quote: quote(&message.reply_snippet),
                    link_preview: message.link_preview.map(LinkPreview::from_wire),
                    attachments: attachments(&message.attachments),
                }))
            }
            Some(Body::Acknowledgement(ack)) => Reading {
                body: (!self.card_update_delivered(&ack.message_id)?
                    && !self.sent_quietly(&sender, &ack.message_id))
                .then_some(EventBody::Delivered {
                    to: from,
                    message_id: ack.message_id,
                }),
                receipt: None,
            },
            Some(Body::ContactCardUpdate(update)) => {
                match self.apply_card_update(&sender, &contact, &update)? {
                    CardUpdate::Applied(relay_urls) => {
                        owed(Some(EventBody::ContactRelaysChanged {
                            contact: from,
                            relay_urls,
                        }))
                    }
                    CardUpdate::Older => owed(None),
                    CardUpdate::Forged => Reading::NOTHING,
                }
            }
            Some(Body::ContactAcceptance(_)) => {
                self.promote_outgoing_request(&contact)?;
                owed(Some(EventBody::Accepted {
                    by: from,
                    acceptance_id: id.clone(),
                }))
            }
            Some(
                body @ (Body::Reaction(_)
                | Body::ScreenshotNotice(_)
                | Body::EphemeralState(_)
                | Body::RelayRecommendation(_)),
            ) => owed(received_content(from, contact.relationship, &id, body)),
            // Which links an older app uses for the chat. Pigeon uses relays.
            Some(Body::TransportState(_)) => owed(None),
            Some(
                body @ (Body::Edit(_) | Body::Deletion(_) | Body::ReadReceipt(_) | Body::Typing(_)),
            ) => super::changes::direct_change(from, id, body),
            None => Reading::NOTHING,
        })
    }

    /// Makes an outgoing request a contact, as the core does when the peer
    /// accepts or replies.
    fn promote_outgoing_request(&mut self, contact: &Contact) -> Result<(), ClientError> {
        if contact.relationship != Relationship::OutgoingRequest {
            return Ok(());
        }
        if let Some(stored) = self.directory.find_mut(&contact.member_id) {
            stored.relationship = Relationship::Contact;
        }
        self.save()
    }

    /// The directory entry for a sender, adding a first-time sender from the
    /// card on their message request.
    fn sender_contact(
        &mut self,
        sender: &MemberId,
        card_bytes: &[u8],
    ) -> Result<Option<Contact>, ClientError> {
        if let Some(contact) = self.find_by_member(sender) {
            return Ok(Some(contact.clone()));
        }
        // Core already checked the card's member id against the sender.
        let Ok(card) = card::verify(card_bytes) else {
            return Ok(None);
        };
        if card.member_id != *sender {
            return Ok(None);
        }
        let contact = Contact {
            member_id: hex::encode(sender.as_bytes()),
            name: card.name,
            relays: card.relay_urls,
            relationship: Relationship::IncomingRequest,
            trust: TrustLevel::Unverified,
            preferred_relay: None,
        };
        self.directory.contacts.push(contact.clone());
        self.save()?;
        Ok(Some(contact))
    }
}

/// A message's attachments. The core validated each pointer as the message
/// arrived, so none is dropped here in practice.
pub(super) fn attachments(pointers: &[proto::AttachmentPointer]) -> Vec<Attachment> {
    pointers
        .iter()
        .filter_map(|pointer| AttachmentPointer::from_proto(pointer).ok())
        .map(Attachment::of)
        .collect()
}

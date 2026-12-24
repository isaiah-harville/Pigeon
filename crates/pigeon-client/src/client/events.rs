// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! The event stream: core events and relay receipts become host [`Event`]s,
//! and the core forgets each one only after the host acknowledges it.

use std::collections::HashSet;

use pigeon_core::{
    AttachmentPointer, Error as CoreError, ItemCopy, MemberId, PersonId, wire_proto as proto,
};
use sha2::{Digest, Sha256};

use super::content::{quote, received_content};
use super::person_events::named;
use super::relays::CardUpdate;
use super::{
    Client, ClientError, Contact, HeldNote, Relationship, TrustLevel, derived_uuid, new_uuid,
    now_ms,
};
use crate::attachment::Attachment;
use crate::card;
use crate::event::{ContactRef, Event, EventBody, LinkPreview, PersonEvent};

/// Prefix of the ids of `Sent` events.
const SENT_EVENT: &str = "sent:";

/// A message a relay stored, for at least one of the devices it is for, and
/// what its `Sent` event says.
struct Stored {
    /// Names the item and its ciphertext, so the event for a message sent
    /// again is not taken for a repeat of the first one.
    event_id: String,
    message_id: String,
    /// Each device has a copy of its own.
    item_ids: Vec<String>,
}

/// What relays stored that the core still holds.
#[derive(Default)]
pub(super) struct Outbox {
    /// Oldest first, each waiting for the host to acknowledge its event.
    stored: Vec<Stored>,
    /// Items the host is told nothing of: copies for this user's own devices,
    /// and further copies of a message whose event it acknowledged.
    quiet: Vec<String>,
    /// Messages whose event was acknowledged in this run.
    acked: HashSet<String>,
}

impl Outbox {
    /// Lets `message_id`, which is about to be sent again, raise its event
    /// again.
    pub(super) fn sending_again(&mut self, message_id: &str) {
        self.acked.remove(message_id);
    }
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

    pub(super) fn person(event: PersonEvent) -> Self {
        Self::of(EventBody::Person(event))
    }

    pub(super) fn receipt_only(to: MemberId, message_id: String) -> Self {
        Self {
            body: None,
            receipt: Some((to, message_id)),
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
            let is_link_note = matches!(
                event.body,
                Some(proto::app_event::Body::LinkNoteReceived(_))
            );
            let reading = match self.read(event) {
                Err(error) if is_link_note && error.needs_keys() => {
                    self.held_link_note = HeldNote::NeedsKeys;
                    continue;
                }
                reading => reading?,
            };
            self.record(observed)?;
            match reading.body {
                Some(body) => return Ok(Some(Event { id, body })),
                None => self.settle(&id, reading.receipt)?,
            }
        }
        if let Some(wanted) = self.next_wanted_list() {
            return Ok(Some(wanted));
        }
        if let Some(event) = self.next_approval_event()? {
            return Ok(Some(event));
        }
        self.catch_up_linking()?;
        self.forget_quiet_items()?;
        Ok(self.outbox.stored.first().map(|stored| Event {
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
        if self.forget_key_change(id)?
            || self.forget_wanted_list(id)
            || self.forget_approval_event(id)?
        {
            return Ok(());
        }
        let stored = self.outbox.stored.iter();
        if let Some(index) = stored.map(|stored| &stored.event_id).position(|e| e == id) {
            let item_ids = self.outbox.stored[index].item_ids.clone();
            self.forget_items(item_ids)?;
            let stored = self.outbox.stored.remove(index);
            self.outbox.acked.insert(stored.message_id);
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
        let receipt = match &event.body {
            Some(proto::app_event::Body::DirectApplicationReceived(_)) => {
                self.read(event.clone())?.receipt
            }
            _ => None,
        };
        self.settle(id, receipt)?;
        self.schedule_group_receipt(&event, &snapshot.groups);
        Ok(())
    }

    /// Marks an outbound item as stored by its relay. It stays pending in the
    /// core, but is not deposited again, until the host acknowledges the
    /// `Sent` event for it; a crash before that deposits it again. Another
    /// relay's receipt for an item whose `Sent` event was already
    /// acknowledged is ignored, so the host is not handed it again.
    ///
    /// A message to several devices is several items, and its one event comes
    /// with the first of them.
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
        let Some(item) = pending else { return };
        if ItemCopy::of(item_id).is_for_own_device || self.outbox.acked.contains(&message_id) {
            self.outbox.quiet.push(item_id.to_owned());
            return;
        }
        let mut stored = self.outbox.stored.iter_mut();
        if let Some(stored) = stored.find(|stored| stored.message_id == message_id) {
            stored.item_ids.push(item_id.to_owned());
        } else {
            let ciphertext = Sha256::digest(&item.payload);
            self.outbox.stored.push(Stored {
                event_id: format!("{SENT_EVENT}{item_id}:{}", hex::encode(&ciphertext[..8])),
                message_id,
                item_ids: vec![item_id.to_owned()],
            });
        }
    }

    pub(super) fn is_stored(&self, item_id: &str) -> bool {
        let mut stored = self
            .outbox
            .stored
            .iter()
            .flat_map(|stored| &stored.item_ids);
        stored.any(|stored| stored == item_id)
            || self.outbox.quiet.iter().any(|quiet| quiet == item_id)
    }

    fn forget_quiet_items(&mut self) -> Result<(), ClientError> {
        if !self.outbox.quiet.is_empty() {
            self.forget_items(self.outbox.quiet.clone())?;
            self.outbox.quiet.clear();
        }
        Ok(())
    }

    /// Settles, without a receipt, every pending event about one device, or
    /// about any device of a person.
    pub(super) fn settle_events_about(&mut self, who: &PersonId) -> Result<(), ClientError> {
        for event in self.snapshot()?.pending_events {
            use proto::app_event::Body;
            let joined_person;
            let (device, person) = match &event.body {
                Some(Body::DirectApplicationReceived(received)) => {
                    (&received.sender_member_id, &received.sender_person_id)
                }
                Some(Body::DeviceJoinedPerson(joined)) => {
                    joined_person = match named(&joined.account)?.person_id() {
                        PersonId::Account(id) => id.to_vec(),
                        PersonId::Device(_) => Vec::new(),
                    };
                    (&joined.member_id, &joined_person)
                }
                Some(Body::DeviceMissedMessages(missed)) => (&missed.member_id, &missed.person_id),
                Some(Body::MessagesMissed(missed)) => {
                    (&missed.sender_member_id, &missed.sender_person_id)
                }
                _ => continue,
            };
            let is_about = match who {
                PersonId::Device(member) => device == member.as_bytes(),
                PersonId::Account(id) => person == id,
            };
            if is_about {
                self.settle(&event.event_id, None)?;
            }
        }
        Ok(())
    }

    pub(super) fn forget_outbound(&mut self, item_id: &str) -> Result<(), ClientError> {
        self.forget_items(vec![item_id.to_owned()])
    }

    fn forget_items(&mut self, outbound_item_ids: Vec<String>) -> Result<(), ClientError> {
        self.execute_proto(
            format!("ack-outbound:{}", new_uuid()),
            proto::client_command::Body::AcknowledgeEffects(proto::AcknowledgeEffects {
                outbound_item_ids,
                event_ids: Vec::new(),
            }),
        )
    }

    /// Sends the receipt, if one is owed to a contact the core still holds,
    /// and acknowledges the core event. A receipt for one of a person's
    /// devices goes to all of them, since each shows what the others sent. The
    /// receipt's command id derives from the event id, so a retry after a
    /// crash between the two is absorbed by the core instead of repeated. Each
    /// acknowledgement is its own command, because a peer can send one
    /// application id twice and bring back an event id already acknowledged.
    fn settle(&mut self, id: &str, receipt: Option<(MemberId, String)>) -> Result<(), ClientError> {
        if let Some((member, message_id)) = receipt {
            if self.core_relationship(&member)?.is_some() {
                self.send_receipt(id, &member, message_id)?;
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

    fn send_receipt(
        &mut self,
        event_id: &str,
        member: &MemberId,
        message_id: String,
    ) -> Result<(), ClientError> {
        use proto::direct_application::Body;
        let id = derived_uuid(format!("receipt:{event_id}").as_bytes());
        let receipt = proto::DirectApplication {
            application_id: id.clone(),
            body: Some(Body::Acknowledgement(proto::DirectAcknowledgement {
                message_id,
            })),
        };
        let command = self.direct_command(&self.person_behind(member)?, receipt, Vec::new())?;
        match self.execute_proto(id, command) {
            Err(ClientError::Core(CoreError::Directory(_))) => Ok(()),
            sent => sent,
        }
    }

    /// Reads one core event against the directory. A first message from
    /// someone new adds them as a message request, and an acceptance turns
    /// an outgoing request into a contact; the directory is sealed before
    /// the event is returned, so the host never sees a contact the directory
    /// could lose. Reading the same event again changes nothing more.
    fn read(&mut self, event: proto::AppEvent) -> Result<Reading, ClientError> {
        let received = match event.body {
            Some(proto::app_event::Body::DirectApplicationReceived(received)) => received,
            Some(body) => {
                return Ok(match self.read_person_event(&event.event_id, &body)? {
                    Some(reading) => reading,
                    None => self.read_group_event(body),
                });
            }
            None => return Ok(Reading::NOTHING),
        };
        let Ok(sender) = MemberId::from_bytes(&received.sender_member_id) else {
            return Ok(Reading::NOTHING);
        };
        let contact = self.sender_contact(&sender, &received)?;
        let Some(application) = received.application else {
            return Ok(Reading::NOTHING);
        };
        if !received.conversation_id.is_empty() {
            return self.read_own_copy(&sender, received.conversation_id, application);
        }
        let Some(contact) = contact else {
            return self.read_own_device(&sender, application);
        };
        let id = application.application_id;
        let from = ContactRef::from(&contact);
        let owed = |body| Reading {
            body,
            receipt: Some((sender, id.clone())),
        };
        use proto::direct_application::Body;
        Ok(match application.body {
            Some(Body::Message(message)) => {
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
        self.tell_of_acceptance(contact)?;
        if let Some(stored) = self.directory.find_mut(&contact.member_id) {
            stored.relationship = Relationship::Contact;
        }
        self.save()
    }

    /// The directory entry for a sender, adding a first-time sender from the
    /// card on their message request, or as another device of someone known.
    fn sender_contact(
        &mut self,
        sender: &MemberId,
        received: &proto::DirectApplicationReceived,
    ) -> Result<Option<Contact>, ClientError> {
        if let Some(contact) = self.find_by_member(sender) {
            return Ok(Some(contact.clone()));
        }
        if let PersonId::Account(_) = self.person_behind(sender)? {
            if let Some(account) = self.core.account_of(sender)? {
                return self.join_person(sender, &account);
            }
        }
        let Ok(card) = card::verify(&received.sender_contact_card) else {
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
            account: None,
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

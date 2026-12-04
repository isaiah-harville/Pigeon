// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine as _;
use pigeon_core::{wire_proto as proto, ClientCommand};
use pigeon_mesh::{EnvelopeType, MeshPacket, SessionEnvelope};
use sha2::{Digest, Sha256};

use super::{
    new_uuid, now_ms, Contact, Delivery, Deposit, Engine, EngineError, HistoryEntry, Relationship,
};
use crate::card;

impl Engine {
    pub fn send_text(&mut self, contact: &Contact, text: &str) -> Result<String, EngineError> {
        let text = text.trim();
        if text.is_empty() {
            return Err(EngineError::NotAllowed("message is empty"));
        }
        if text.len() > pigeon_core::MAX_DIRECT_MESSAGE_BYTES / 2 {
            return Err(EngineError::NotAllowed("message is too long"));
        }
        let current = self
            .find_by_member(&contact.member()?)
            .cloned()
            .ok_or_else(|| EngineError::UnknownContact(contact.name.clone()))?;
        match current.relationship {
            Relationship::IncomingRequest => {
                return Err(EngineError::NotAllowed(
                    "accept this message request before replying (`accept <name>`)",
                ))
            }
            Relationship::OutgoingRequest
                if self
                    .history(&current.member_id)
                    .iter()
                    .any(|entry| entry.mine && !entry.system) =>
            {
                return Err(EngineError::NotAllowed(
                    "you sent an introduction; you can send more after they accept",
                ))
            }
            _ => {}
        }
        let id = new_uuid();
        let now = now_ms();
        let recipient = current.member()?;
        let command = if current.relationship == Relationship::OutgoingRequest {
            ClientCommand::send_direct_message_request(&id, recipient, text, now, self.card()?)?
        } else {
            ClientCommand::send_direct_text(&id, recipient, text, "", now)?
        };
        self.execute(command)?;
        self.record(
            &current.member_id,
            HistoryEntry::message(id.clone(), true, text.to_owned(), now, None),
        )?;
        Ok(id)
    }

    /// Accepts an incoming message request and tells the requester.
    pub fn accept(&mut self, contact: &Contact) -> Result<(), EngineError> {
        if contact.relationship != Relationship::IncomingRequest {
            return Err(EngineError::NotAllowed(
                "that contact has no pending request",
            ));
        }
        let member = contact.member()?;
        self.execute(ClientCommand::set_pairwise_relationship(
            format!(
                "set-pairwise-relationship:{}:contact",
                hex::encode(Sha256::digest(member.as_bytes()))
            ),
            member,
            proto::PairwiseRelationship::Contact,
        )?)?;
        if let Some(stored) = self.contact_mut(&contact.member_id) {
            stored.relationship = Relationship::Contact;
        }
        self.save()?;
        let id = new_uuid();
        self.execute(ClientCommand::send_direct_contact_acceptance(&id, member)?)?;
        self.record(
            &contact.member_id,
            HistoryEntry::system(id, true, "accepted the message request".into()),
        )
    }

    /// Everything the core still wants deposited on a relay. Re-derived from
    /// the durable snapshot each time, so a crash or a lost receipt simply
    /// means the item is deposited again (the recipient deduplicates).
    pub fn pending_deposits(&self) -> Result<Vec<Deposit>, EngineError> {
        let me = self.mailbox_address().to_vec();
        Ok(self
            .snapshot()?
            .pending_outbound
            .into_iter()
            .filter(|item| {
                item.kind == proto::OutboundKind::Pairwise as i32
                    && !item.local_only
                    && !item.payload.is_empty()
                    && card::is_valid_relay_url(&item.relay_url)
            })
            .filter_map(|item| {
                let recipient: [u8; 32] = item.destination.as_slice().try_into().ok()?;
                let envelope = SessionEnvelope::new(
                    EnvelopeType::Pairwise,
                    me.clone(),
                    recipient.to_vec(),
                    item.payload,
                );
                // One hop: an addressed relay delivery must not be re-flooded
                // onto the recipient's nearby links.
                let packet = MeshPacket::new(MeshPacket::random_id(), 1, envelope.encode());
                Some(Deposit {
                    item_id: item.item_id,
                    relay_url: item.relay_url,
                    recipient,
                    frame: B64.encode(packet.encode()),
                })
            })
            .collect())
    }

    /// Records the relay's durable-storage receipt for an outbound item. A
    /// message's outbound item id is its message id, so the receipt is what
    /// marks the message sent. History is sealed before the core forgets the
    /// item, so a crash in between redeposits a message already shown as
    /// sent instead of leaving a stored one unmarked.
    pub fn deposit_confirmed(&mut self, item_id: &str) -> Result<(), EngineError> {
        let stored = self.app.history.values_mut().flatten().find(|entry| {
            entry.mine && !entry.system && entry.id == item_id && entry.delivery.is_none()
        });
        if let Some(entry) = stored {
            entry.delivery = Some(Delivery::Sent);
            self.save()?;
        }
        self.execute_proto(
            format!("ack-outbound:{item_id}"),
            proto::client_command::Body::AcknowledgeEffects(proto::AcknowledgeEffects {
                outbound_item_ids: vec![item_id.to_owned()],
                event_ids: Vec::new(),
            }),
        )?;
        Ok(())
    }
}

// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

use pigeon_core::wire_proto as proto;
use pigeon_mesh::{EnvelopeType, MeshPacket, SessionEnvelope};

use super::{
    base64_encode, new_uuid, now_ms, Contact, Delivery, Deposit, Engine, EngineError, HistoryEntry,
    Relationship,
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
            .find_by_identity(&contact.identity_bytes())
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
                    .history(&current.identity)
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
        let sender_contact_card = if current.relationship == Relationship::OutgoingRequest {
            self.card()?
        } else {
            Vec::new()
        };
        self.send_application(
            &current,
            proto::DirectApplication {
                application_id: id.clone(),
                body: Some(proto::direct_application::Body::Message(
                    proto::DirectMessage {
                        text: text.to_owned(),
                        reply_snippet: String::new(),
                        sender_timestamp_ms: now,
                    },
                )),
            },
            sender_contact_card,
        )?;
        self.record(
            &current.identity,
            HistoryEntry {
                id: id.clone(),
                mine: true,
                text: text.to_owned(),
                at_ms: now,
                delivery: Some(Delivery::Sent),
                system: false,
            },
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
        self.execute_proto(
            format!("set-pairwise-relationship:{}:contact", contact.identity),
            proto::client_command::Body::SetPairwiseRelationship(proto::SetPairwiseRelationship {
                identity: contact.identity_bytes().to_vec(),
                relationship: proto::PairwiseRelationship::Contact as i32,
            }),
        )?;
        if let Some(stored) = self.contact_mut(&contact.identity) {
            stored.relationship = Relationship::Contact;
        }
        self.save()?;
        let id = new_uuid();
        self.send_application(
            contact,
            proto::DirectApplication {
                application_id: id.clone(),
                body: Some(proto::direct_application::Body::ContactAcceptance(
                    proto::DirectContactAcceptance {},
                )),
            },
            Vec::new(),
        )?;
        self.record(
            &contact.identity,
            HistoryEntry {
                id,
                mine: true,
                text: "accepted the message request".into(),
                at_ms: now_ms(),
                delivery: None,
                system: true,
            },
        )
    }

    pub(super) fn send_application(
        &mut self,
        contact: &Contact,
        application: proto::DirectApplication,
        sender_contact_card: Vec<u8>,
    ) -> Result<(), EngineError> {
        let command_id = format!("send-direct:{}", application.application_id);
        self.execute_proto(
            command_id,
            proto::client_command::Body::SendDirectApplication(proto::SendDirectApplication {
                recipient_identity: contact.identity_bytes().to_vec(),
                application: Some(application),
                local_only: false,
                sender_contact_card,
            }),
        )?;
        Ok(())
    }

    /// Everything the core still wants deposited on a relay. Re-derived from
    /// the durable snapshot each time, so a crash or a lost receipt simply
    /// means the item is deposited again (the recipient deduplicates).
    pub fn pending_deposits(&self) -> Result<Vec<Deposit>, EngineError> {
        let me = self.public_identity().to_vec();
        Ok(self
            .snapshot()?
            .pending_outbound
            .into_iter()
            .filter(|item| {
                item.kind == proto::OutboundKind::Pairwise as i32
                    && !item.local_only
                    && item.destination.len() == 32
                    && !item.payload.is_empty()
                    && card::is_valid_relay_url(&item.relay_url)
            })
            .map(|item| {
                let envelope = SessionEnvelope::new(
                    EnvelopeType::Pairwise,
                    me.clone(),
                    item.destination.clone(),
                    item.payload,
                );
                // One hop: an addressed relay delivery must not be re-flooded
                // onto the recipient's nearby links.
                let packet = MeshPacket::new(MeshPacket::random_id(), 1, envelope.encode());
                Deposit {
                    item_id: item.item_id,
                    relay_url: item.relay_url,
                    recipient: item.destination.try_into().unwrap(),
                    frame: base64_encode(&packet.encode()),
                }
            })
            .collect())
    }

    /// Records the relay's durable-storage receipt for an outbound item.
    pub fn deposit_confirmed(&mut self, item_id: &str) -> Result<(), EngineError> {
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

// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

use std::collections::HashMap;

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine as _;
use pigeon_core::{wire_proto as proto, ClientCommand, MemberId, SigningPublicKey};
use pigeon_mesh::{EnvelopeType, MeshPacket, SessionEnvelope};
use sha2::{Digest, Sha256};

use super::{
    new_uuid, now_ms, Contact, Delivery, Deposit, Engine, EngineError, HistoryEntry, Relationship,
};
use crate::{card, route};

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

    /// Everything the core still wants deposited on a relay mailbox, as
    /// [`route::route`] decides. Re-derived from the durable snapshot each
    /// time, so a crash or a lost receipt simply means the item is deposited
    /// again (the recipient deduplicates). This client has no nearby links, so
    /// an item routed only to them stays pending.
    ///
    /// An item for a contact whose card lists several relays yields one
    /// deposit per relay, as the app sends it, so one relay being down does
    /// not hold the message. The first relay to store it retires the item.
    pub fn pending_deposits(&self) -> Result<Vec<Deposit>, EngineError> {
        let me = self.mailbox_address().to_vec();
        let snapshot = self.snapshot()?;
        let advertised = self.advertised_relays(&snapshot);
        Ok(snapshot
            .pending_outbound
            .into_iter()
            .flat_map(|item| {
                let Ok(route::Action::Pairwise(pairwise)) = route::route(&item) else {
                    return Vec::new();
                };
                let Some(routed) = pairwise.links.relay_url() else {
                    return Vec::new();
                };
                let relays = match advertised.get(&pairwise.recipient) {
                    Some(relays) if !relays.is_empty() => relays.clone(),
                    _ => vec![routed.to_owned()],
                };
                let envelope = SessionEnvelope::new(
                    EnvelopeType::Pairwise,
                    me.clone(),
                    pairwise.recipient.to_vec(),
                    pairwise.payload,
                );
                // One hop: an addressed relay delivery must not be re-flooded
                // onto the recipient's nearby links.
                let packet = MeshPacket::new(MeshPacket::random_id(), 1, envelope.encode());
                let frame = B64.encode(packet.encode());
                relays
                    .into_iter()
                    .map(|relay_url| Deposit {
                        item_id: item.item_id.clone(),
                        relay_url,
                        recipient: pairwise.recipient,
                        frame: frame.clone(),
                    })
                    .collect()
            })
            .collect())
    }

    /// The relays on each contact's latest card, keyed by mailbox address.
    /// The core learns a contact's root key, and so its mailbox, when the
    /// chat opens; until then its items name the card's first relay.
    fn advertised_relays(
        &self,
        snapshot: &proto::ClientSnapshot,
    ) -> HashMap<[u8; 32], Vec<String>> {
        snapshot
            .pairwise_contacts
            .iter()
            .filter_map(|state| {
                let key = SigningPublicKey::from_bytes(&state.identity).ok()?;
                let member = MemberId::from_bytes(&state.member_id).ok()?;
                let relays = self
                    .find_by_member(&member)?
                    .relays
                    .iter()
                    .filter(|url| card::is_valid_relay_url(url))
                    .cloned()
                    .collect();
                Some((pigeon_core::mailbox_address(&key), relays))
            })
            .collect()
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

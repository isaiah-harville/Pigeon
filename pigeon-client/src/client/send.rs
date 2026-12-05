// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

use std::collections::HashMap;

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine as _;
use pigeon_core::{wire_proto as proto, ClientCommand, MemberId};
use pigeon_mesh::{EnvelopeType, MeshPacket, SessionEnvelope};

use super::{new_uuid, now_ms, Client, ClientError, Contact, Deposit, Relationship};
use crate::{card, route};

impl Client {
    /// Queues a text and returns its message id, which `Sent` and
    /// `Delivered` events name later. The host records the text itself.
    pub fn send_text(&mut self, contact: &Contact, text: &str) -> Result<String, ClientError> {
        let text = message_text(text, pigeon_core::MAX_DIRECT_MESSAGE_BYTES)?;
        let current = self
            .find_by_member(&contact.member()?)
            .cloned()
            .ok_or_else(|| ClientError::UnknownContact(contact.name.clone()))?;
        match current.relationship {
            Relationship::IncomingRequest => {
                return Err(ClientError::NotAllowed(
                    "accept this message request before replying (`accept <name>`)",
                ))
            }
            Relationship::OutgoingRequest if self.introduction_sent(&current)? => {
                return Err(ClientError::NotAllowed(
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
        Ok(id)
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
    /// [`route::route`] decides, that no relay has stored yet. Re-derived
    /// from the durable snapshot each time, so a crash or a lost receipt
    /// simply means the item is deposited again (the recipient deduplicates).
    /// This client has no nearby links, so an item routed only to them stays
    /// pending.
    ///
    /// An item for a contact whose card lists several relays yields one
    /// deposit per relay, as the app sends it, so one relay being down does
    /// not hold the message. The first relay to store it retires the item.
    pub fn pending_deposits(&self) -> Result<Vec<Deposit>, ClientError> {
        let me = self.mailbox_address().to_vec();
        let snapshot = self.snapshot()?;
        let advertised = self.advertised_relays(&snapshot);
        Ok(snapshot
            .pending_outbound
            .into_iter()
            .filter(|item| !self.is_stored(&item.item_id))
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

    /// The relays on each contact's latest card, keyed by the mailbox the
    /// core delivers that contact's chat objects to. Before the chat opens
    /// that is the mailbox address on the card, which nothing has
    /// authenticated yet; a card that claims a mailbox another contact's
    /// root key owns, or that a second unopened card also claims, is left
    /// out, so its items keep the relay the core named.
    fn advertised_relays(
        &self,
        snapshot: &proto::ClientSnapshot,
    ) -> HashMap<[u8; 32], Vec<String>> {
        let mut authenticated = HashMap::new();
        let mut claimed: HashMap<[u8; 32], Option<Vec<String>>> = HashMap::new();
        for state in &snapshot.pairwise_contacts {
            let Ok(address) = <[u8; 32]>::try_from(state.mailbox_address.as_slice()) else {
                continue;
            };
            let Some(contact) = MemberId::from_bytes(&state.member_id)
                .ok()
                .and_then(|member| self.find_by_member(&member))
            else {
                continue;
            };
            let relays: Vec<String> = contact
                .relays
                .iter()
                .filter(|url| card::is_valid_relay_url(url))
                .cloned()
                .collect();
            if state.identity.is_empty() {
                claimed
                    .entry(address)
                    .and_modify(|entry| *entry = None)
                    .or_insert(Some(relays));
            } else {
                authenticated.insert(address, relays);
            }
        }
        for (address, relays) in claimed {
            if let Some(relays) = relays {
                authenticated.entry(address).or_insert(relays);
            }
        }
        authenticated
    }

    /// Records the relay's durable-storage receipt for an outbound item. The
    /// host learns it from a `Sent` event; the core forgets the item only
    /// when the host acknowledges that event.
    pub fn deposit_confirmed(&mut self, item_id: &str) {
        self.mark_stored(item_id, item_id.to_owned());
    }
}

/// `text` trimmed, refused when empty or over half of `max_bytes`, which
/// leaves the core room for its own encoding.
pub(super) fn message_text(text: &str, max_bytes: usize) -> Result<&str, ClientError> {
    let text = text.trim();
    if text.is_empty() {
        return Err(ClientError::NotAllowed("message is empty"));
    }
    if text.len() > max_bytes / 2 {
        return Err(ClientError::NotAllowed("message is too long"));
    }
    Ok(text)
}

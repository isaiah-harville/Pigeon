// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

use pigeon_core::{wire_proto as proto, Error as CoreError};
use pigeon_mesh::{EnvelopeType, MeshPacket, SessionEnvelope};
use sha2::{Digest, Sha256};

use super::{
    new_uuid, now_ms, Contact, Delivery, Disposition, Engine, EngineError, HistoryEntry, Notice,
    Relationship,
};
use crate::card;

impl Engine {
    /// Applies one relay envelope (the base64-decoded `ciphertext` field).
    pub fn receive(&mut self, frame: &[u8]) -> (Disposition, Vec<Notice>) {
        let Ok(packet) = MeshPacket::decode(frame) else {
            return (Disposition::Consumed, Vec::new());
        };
        let Ok(envelope) = SessionEnvelope::decode(&packet.payload) else {
            return (Disposition::Consumed, Vec::new());
        };
        if envelope.kind != EnvelopeType::Pairwise || envelope.recipient != self.public_identity() {
            return (Disposition::Consumed, Vec::new());
        }
        // Keyed by the envelope, not the mesh packet id, so a re-deposit of
        // the same ciphertext under a fresh packet id is still one command.
        let request_id = format!("pairwise-{}", hex::encode(Sha256::digest(&packet.payload)));
        let applied = self.execute_proto(
            format!("pairwise-message:{request_id}"),
            proto::client_command::Body::ApplyInbound(proto::ApplyInbound {
                kind: proto::OutboundKind::Pairwise as i32,
                payload: envelope.payload,
                request_id,
                now_ms: now_ms(),
            }),
        );
        match applied {
            Ok(()) => match self.absorb_pending_events() {
                Ok(notices) => (Disposition::Consumed, notices),
                Err(_) => (Disposition::Retry, Vec::new()),
            },
            Err(EngineError::Core(error)) if is_permanent(&error) => {
                (Disposition::Consumed, Vec::new())
            }
            Err(_) => (Disposition::Retry, Vec::new()),
        }
    }

    /// Reduces the core's pending events into history, seals that history,
    /// and only then acknowledges the events.
    pub(super) fn absorb_pending_events(&mut self) -> Result<Vec<Notice>, EngineError> {
        let events = self.snapshot()?.pending_events;
        if events.is_empty() {
            return Ok(Vec::new());
        }
        let mut notices = Vec::new();
        let mut acknowledgements = Vec::new();
        let mut event_ids = Vec::new();
        for event in events {
            event_ids.push(event.event_id.clone());
            let Some(proto::app_event::Body::DirectApplicationReceived(received)) = event.body
            else {
                continue;
            };
            if let Some(ack) = self.absorb_direct(received, &mut notices)? {
                acknowledgements.push(ack);
            }
        }
        self.save()?;
        for (contact, message_id) in acknowledgements {
            self.send_application(
                &contact,
                proto::DirectApplication {
                    application_id: new_uuid(),
                    body: Some(proto::direct_application::Body::Acknowledgement(
                        proto::DirectAcknowledgement { message_id },
                    )),
                },
                Vec::new(),
            )?;
        }
        let digest = Sha256::digest(event_ids.join("\n").as_bytes());
        self.execute_proto(
            format!("ack-events:{}", hex::encode(digest)),
            proto::client_command::Body::AcknowledgeEffects(proto::AcknowledgeEffects {
                outbound_item_ids: Vec::new(),
                event_ids,
            }),
        )?;
        Ok(notices)
    }

    /// Returns the (contact, application id) to acknowledge, if any.
    fn absorb_direct(
        &mut self,
        received: proto::DirectApplicationReceived,
        notices: &mut Vec<Notice>,
    ) -> Result<Option<(Contact, String)>, EngineError> {
        let Ok(sender) = <[u8; 32]>::try_from(received.sender_identity.as_slice()) else {
            return Ok(None);
        };
        let contact = match self.find_by_identity(&sender).cloned() {
            Some(contact) => contact,
            None => {
                // Core already verified the card and admitted the request.
                let Ok(card) = card::verify(&received.sender_contact_card) else {
                    return Ok(None);
                };
                if card.identity != sender {
                    return Ok(None);
                }
                let contact = Contact {
                    identity: hex::encode(sender),
                    name: card.name,
                    relays: card.relay_urls,
                    relationship: Relationship::IncomingRequest,
                    verified: false,
                };
                self.app.contacts.push(contact.clone());
                contact
            }
        };
        let Some(application) = received.application else {
            return Ok(None);
        };
        let id = application.application_id.clone();
        use proto::direct_application::Body;
        match application.body {
            Some(Body::Message(message)) => {
                if self
                    .history(&contact.identity)
                    .iter()
                    .any(|entry| entry.id == id)
                {
                    return Ok(Some((contact, id)));
                }
                let text = card::sanitize_message(&message.text);
                self.push_history(
                    &contact.identity,
                    HistoryEntry {
                        id: id.clone(),
                        mine: false,
                        text: text.clone(),
                        at_ms: now_ms(),
                        delivery: None,
                        system: false,
                    },
                );
                notices.push(if contact.relationship == Relationship::IncomingRequest {
                    Notice::Request {
                        from: contact.name.clone(),
                        text,
                    }
                } else {
                    Notice::Message {
                        from: contact.name.clone(),
                        text,
                    }
                });
                Ok(Some((contact, id)))
            }
            Some(Body::Acknowledgement(ack)) => {
                if let Some(entry) = self
                    .app
                    .history
                    .get_mut(&contact.identity)
                    .and_then(|history| history.iter_mut().find(|entry| entry.id == ack.message_id))
                {
                    if entry.delivery != Some(Delivery::Delivered) {
                        entry.delivery = Some(Delivery::Delivered);
                        notices.push(Notice::Delivered {
                            to: contact.name.clone(),
                        });
                    }
                }
                Ok(None)
            }
            Some(Body::ContactAcceptance(_)) => {
                if let Some(stored) = self.contact_mut(&contact.identity) {
                    if stored.relationship == Relationship::OutgoingRequest {
                        stored.relationship = Relationship::Contact;
                        notices.push(Notice::Accepted {
                            by: contact.name.clone(),
                        });
                    }
                }
                self.push_system(&contact.identity, &id, "accepted your message request");
                Ok(Some((contact, id)))
            }
            Some(Body::Reaction(reaction)) => {
                let text = match reaction.emoji {
                    Some(emoji) => format!("reacted {}", card::sanitize_message(&emoji)),
                    None => "removed a reaction".into(),
                };
                notices.push(Notice::System {
                    from: contact.name.clone(),
                    text: text.clone(),
                });
                self.push_system(&contact.identity, &id, &text);
                Ok(Some((contact, id)))
            }
            Some(Body::ScreenshotNotice(_)) => {
                let text = "took a screenshot";
                notices.push(Notice::System {
                    from: contact.name.clone(),
                    text: text.into(),
                });
                self.push_system(&contact.identity, &id, text);
                Ok(Some((contact, id)))
            }
            Some(Body::RelayRecommendation(recommendation)) => {
                let urls: Vec<_> = recommendation
                    .relay_urls
                    .into_iter()
                    .filter(|url| card::is_valid_relay_url(url))
                    .collect();
                let text = format!("shared a relay: {}", urls.join(", "));
                notices.push(Notice::System {
                    from: contact.name.clone(),
                    text: text.clone(),
                });
                self.push_system(&contact.identity, &id, &text);
                Ok(Some((contact, id)))
            }
            // Ephemeral and transport-mode toggles are phone UI state; the
            // terminal acknowledges them so the sender's status settles.
            Some(Body::EphemeralState(_)) | Some(Body::TransportState(_)) => {
                Ok(Some((contact, id)))
            }
            None => Ok(None),
        }
    }
}

/// A failure about the message itself gives the same answer on every
/// redelivery, so the relay copy is consumed; anything about this device may
/// clear and keeps the copy. Mirrors the app's `TransportMessageDisposition`.
fn is_permanent(error: &CoreError) -> bool {
    matches!(
        error,
        CoreError::InvalidKey
            | CoreError::InvalidSignature
            | CoreError::MalformedBundle
            | CoreError::NotAPreKeyMessage
            | CoreError::SessionCreation(_)
            | CoreError::Decryption(_)
            | CoreError::ResourceLimit(_)
            | CoreError::UnsupportedVersion { .. }
    )
}

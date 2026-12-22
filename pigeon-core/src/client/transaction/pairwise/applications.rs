//! What an authenticated 1:1 application does: one event for the host, or
//! nothing when the host has had it already.

use sha2::{Digest, Sha256};

use super::derived_item_id;
use super::outbound::{direct_application_payload, holds_pending_share};
use crate::client::transaction::PigeonClient;
use crate::client::{AppEvent, ClientOutput, OutboundItem};
use crate::storage::StateStore;
use crate::wire::{PROTOCOL_VERSION, proto, validate_direct_application};
use crate::{Error, SecureIdentity};

/// An application that arrived in a contact's chat.
pub(in crate::client::transaction) struct DirectArrival<'a> {
    pub(in crate::client::transaction) contact: usize,
    pub(in crate::client::transaction) application: proto::DirectApplication,
    pub(in crate::client::transaction) sender_contact_card: Vec<u8>,
    pub(in crate::client::transaction) suppressed: bool,
    pub(in crate::client::transaction) envelope_hash: &'a [u8],
}

impl<S: StateStore, I: SecureIdentity> PigeonClient<S, I> {
    /// Raises one event for each application id a sender uses. The sender picks
    /// the id and the event id derives from it, so an id the core remembers
    /// raises nothing: a resend after a lost receipt gets another receipt, and
    /// a reused id cannot bring back an event the host has acknowledged. An id
    /// that has aged out raises its event again, with the same event id, which
    /// hosts deduplicate by.
    pub(in crate::client::transaction) fn stage_receive_application(
        &self,
        arrival: DirectArrival,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
    ) -> Result<(), Error> {
        let application = arrival.application;
        validate_direct_application(&application)?;
        if arrival.suppressed {
            return Ok(());
        }
        let contact = &candidate.pairwise_contacts[arrival.contact];
        let digest = application_digest(&contact.member_id, &application.application_id);
        let event_id = format!("direct-application:{digest:x}");
        let awaits_host = candidate
            .pending_events
            .iter()
            .any(|event| event.event_id == event_id);
        if awaits_host {
            return Ok(());
        }
        if candidate
            .consumed_pairwise_envelope_hashes
            .iter()
            .any(|seen| seen.as_slice() == digest.as_slice())
        {
            return self.stage_repeat_receipt(
                arrival.contact,
                &application,
                arrival.envelope_hash,
                candidate,
                output,
            );
        }
        if let Some(proto::direct_application::Body::Acknowledgement(ack)) = &application.body {
            candidate.pending_outbound.retain(|item| {
                item.item_id != ack.message_id
                    || item.kind != proto::OutboundKind::Pairwise as i32
                    || item.destination != contact.mailbox_address
            });
        }
        output.events.push(AppEvent {
            inner: proto::AppEvent {
                version: PROTOCOL_VERSION,
                event_id,
                body: Some(proto::app_event::Body::DirectApplicationReceived(
                    proto::DirectApplicationReceived {
                        sender_identity: contact.identity.clone(),
                        application: Some(application),
                        sender_contact_card: arrival.sender_contact_card,
                        sender_member_id: contact.member_id.clone(),
                    },
                )),
            },
        });
        remember_pairwise_digest(candidate, digest.to_vec());
        Ok(())
    }

    /// Answers a resend the host has already recorded, in its place, for the
    /// kinds of application a host sends a delivery receipt for.
    fn stage_repeat_receipt(
        &self,
        contact: usize,
        repeated: &proto::DirectApplication,
        envelope_hash: &[u8],
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
    ) -> Result<(), Error> {
        use proto::direct_application::Body;
        if matches!(
            repeated.body,
            Some(
                Body::Acknowledgement(_)
                    | Body::Edit(_)
                    | Body::Deletion(_)
                    | Body::ReadReceipt(_)
                    | Body::Typing(_)
            ) | None
        ) || holds_pending_share(candidate, contact)
        {
            return Ok(());
        }
        let receipt_id = derived_item_id("repeat-receipt", envelope_hash);
        let receipt = proto::DirectApplication {
            application_id: receipt_id.clone(),
            body: Some(Body::Acknowledgement(proto::DirectAcknowledgement {
                message_id: repeated.application_id.clone(),
            })),
        };
        let items = self.stage_pairwise_payload(
            &receipt_id,
            contact,
            direct_application_payload(receipt, Vec::new()),
            false,
            candidate,
        )?;
        output
            .outbound
            .extend(items.into_iter().map(|inner| OutboundItem { inner }));
        Ok(())
    }
}

/// Remembers the digest of an envelope or an application, oldest out first. A
/// message takes two of the entries, so the core remembers at least the last
/// 512 applications.
pub(in crate::client::transaction) fn remember_pairwise_digest(
    candidate: &mut proto::ClientCheckpoint,
    digest: Vec<u8>,
) {
    if candidate.consumed_pairwise_envelope_hashes.len() >= crate::MAX_PENDING_OUTBOUND_ENTRIES {
        candidate.consumed_pairwise_envelope_hashes.remove(0);
    }
    candidate.consumed_pairwise_envelope_hashes.push(digest);
}

fn application_digest(
    sender_member_id: &[u8],
    application_id: &str,
) -> sha2::digest::Output<Sha256> {
    let mut digest = Sha256::new();
    digest.update(b"pigeon.direct-application.event.v2\0");
    digest.update(sender_member_id);
    digest.update(application_id.as_bytes());
    digest.finalize()
}

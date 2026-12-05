// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Bounds on the applications that travel in a 1:1 chat.

use super::{
    MAX_DIRECT_MESSAGE_BYTES, MAX_DIRECT_REACTION_BYTES, MAX_DIRECT_RELAY_URLS,
    MAX_RELAY_URL_BYTES, MAX_STABLE_ID_BYTES, check_bytes, check_count, proto,
    validate_link_preview,
};
use crate::Error;
use crate::message_change::MAX_READ_RECEIPT_IDS;

pub(crate) fn validate_direct_application(
    application: &proto::DirectApplication,
) -> Result<(), Error> {
    if application.application_id.is_empty() {
        return Err(Error::MalformedBundle);
    }
    check_bytes(
        application.application_id.len(),
        MAX_STABLE_ID_BYTES,
        "direct application id",
    )?;
    match application.body.as_ref().ok_or(Error::MalformedBundle)? {
        proto::direct_application::Body::Edit(edit) => {
            validate_referenced_message_id(&edit.message_id)?;
            check_bytes(
                edit.text.len(),
                MAX_DIRECT_MESSAGE_BYTES,
                "direct edit text",
            )
        }
        proto::direct_application::Body::Deletion(deletion) => {
            validate_referenced_message_id(&deletion.message_id)
        }
        proto::direct_application::Body::ReadReceipt(receipt) => {
            if receipt.message_ids.is_empty() {
                return Err(Error::MalformedBundle);
            }
            check_count(
                receipt.message_ids.len(),
                MAX_READ_RECEIPT_IDS,
                "direct read receipt ids",
            )?;
            receipt
                .message_ids
                .iter()
                .try_for_each(|id| validate_referenced_message_id(id))
        }
        proto::direct_application::Body::Typing(_) => Ok(()),
        proto::direct_application::Body::Message(message) => {
            if (message.text.is_empty() && message.attachments.is_empty())
                || message.sender_timestamp_ms < 0
            {
                return Err(Error::MalformedBundle);
            }
            crate::attachment::parse_attachments(&message.attachments)?;
            check_bytes(
                message.reply_snippet.len(),
                MAX_STABLE_ID_BYTES,
                "direct reply snippet",
            )?;
            check_bytes(
                message.text.len(),
                MAX_DIRECT_MESSAGE_BYTES,
                "direct message text",
            )?;
            match &message.link_preview {
                Some(preview) => {
                    validate_link_preview(preview, &message.text, &message.attachments)
                }
                None => Ok(()),
            }
        }
        proto::direct_application::Body::Acknowledgement(acknowledgement) => {
            validate_referenced_message_id(&acknowledgement.message_id)
        }
        proto::direct_application::Body::Reaction(reaction) => {
            validate_referenced_message_id(&reaction.message_id)?;
            if let Some(emoji) = &reaction.emoji {
                if emoji.is_empty() {
                    return Err(Error::MalformedBundle);
                }
                check_bytes(emoji.len(), MAX_DIRECT_REACTION_BYTES, "direct reaction")?;
            }
            Ok(())
        }
        proto::direct_application::Body::EphemeralState(_) => Ok(()),
        proto::direct_application::Body::TransportState(state) => {
            match proto::DirectTransportMode::try_from(state.mode)
                .map_err(|_| Error::MalformedBundle)?
            {
                proto::DirectTransportMode::Relay | proto::DirectTransportMode::Local => Ok(()),
                proto::DirectTransportMode::Unspecified => Err(Error::MalformedBundle),
            }
        }
        proto::direct_application::Body::ScreenshotNotice(_)
        | proto::direct_application::Body::ContactAcceptance(_) => Ok(()),
        proto::direct_application::Body::ContactCardUpdate(update) => {
            if update.contact_card.is_empty() {
                return Err(Error::MalformedBundle);
            }
            crate::identity::ContactCard::decode(&update.contact_card).map(|_| ())
        }
        proto::direct_application::Body::RelayRecommendation(recommendation) => {
            if recommendation.relay_urls.is_empty() {
                return Err(Error::MalformedBundle);
            }
            check_count(
                recommendation.relay_urls.len(),
                MAX_DIRECT_RELAY_URLS,
                "direct relay urls",
            )?;
            for relay_url in &recommendation.relay_urls {
                check_bytes(relay_url.len(), MAX_RELAY_URL_BYTES, "relay url")?;
                if !(relay_url.starts_with("https://") || relay_url.starts_with("wss://")) {
                    return Err(Error::MalformedBundle);
                }
            }
            Ok(())
        }
    }
}

fn validate_referenced_message_id(message_id: &str) -> Result<(), Error> {
    if message_id.is_empty() {
        return Err(Error::MalformedBundle);
    }
    check_bytes(message_id.len(), MAX_STABLE_ID_BYTES, "direct message id")
}

/// What a relay may do with the item that carries `application`.
pub(crate) fn direct_delivery(application: &proto::DirectApplication) -> proto::OutboundDelivery {
    match application.body {
        Some(
            proto::direct_application::Body::Edit(_)
            | proto::direct_application::Body::Deletion(_)
            | proto::direct_application::Body::ReadReceipt(_),
        ) => proto::OutboundDelivery::Quiet,
        Some(proto::direct_application::Body::Typing(_)) => proto::OutboundDelivery::Live,
        _ => proto::OutboundDelivery::Unspecified,
    }
}

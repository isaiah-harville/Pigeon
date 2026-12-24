mod direct;
mod limits;
mod link_preview;
mod linked_devices;
mod person;

use prost::Message;

use crate::Error;
use crate::directory::PersonId;

pub(crate) use direct::{direct_delivery, validate_direct_application};
pub use limits::*;
pub(crate) use link_preview::validate_link_preview;
pub(crate) use linked_devices::validate_link_note;
pub(crate) use person::validate_device_note;

#[allow(dead_code)]
pub mod proto {
    include!(concat!(env!("OUT_DIR"), "/pigeon.wire.v1.rs"));
}

pub fn decode_client_command(bytes: &[u8]) -> Result<proto::ClientCommand, Error> {
    let command: proto::ClientCommand = decode_bounded(
        bytes,
        MAX_CLIENT_COMMAND_BYTES,
        Error::ResourceLimit("client command bytes"),
        Error::MalformedBundle,
    )?;
    validate_client_command(&command)?;
    Ok(command)
}

pub(crate) fn validate_client_command(command: &proto::ClientCommand) -> Result<(), Error> {
    check_version("command", command.version, PROTOCOL_VERSION)?;
    check_bytes(command.command_id.len(), MAX_STABLE_ID_BYTES, "command id")?;
    if command.command_id.is_empty() {
        return Err(Error::MalformedBundle);
    }

    match command.body.as_ref().ok_or(Error::MalformedBundle)? {
        proto::client_command::Body::SendGroupEdit(edit) => {
            check_exact_group_id(&edit.group_id)?;
            check_group_message_id(&edit.target_message_id)?;
            check_bytes(
                edit.body.len(),
                MAX_GROUP_APPLICATION_BYTES,
                "group edit bytes",
            )?;
        }
        proto::client_command::Body::SendGroupDeletion(deletion) => {
            check_exact_group_id(&deletion.group_id)?;
            check_group_message_id(&deletion.target_message_id)?;
        }
        proto::client_command::Body::SendGroupReadReceipts(receipts) => {
            check_exact_group_id(&receipts.group_id)?;
            if receipts.messages.is_empty() {
                return Err(Error::MalformedBundle);
            }
            check_count(
                receipts.messages.len(),
                crate::message_change::MAX_READ_RECEIPT_IDS,
                "group read receipt messages",
            )?;
            for message in &receipts.messages {
                if message.original_sender_identity.len() != IDENTITY_KEY_BYTES {
                    return Err(Error::InvalidKey);
                }
                check_group_message_id(&message.message_id)?;
            }
        }
        proto::client_command::Body::SendGroupTyping(typing) => {
            check_exact_group_id(&typing.group_id)?
        }
        proto::client_command::Body::CreateGroupInvite(value) => {
            check_exact_group_id(&value.group_id)?;
            if !matches!(
                proto::GroupInviteMode::try_from(value.mode),
                Ok(proto::GroupInviteMode::Public | proto::GroupInviteMode::Private)
            ) || value.now_ms < 0
                || value.expires_at_ms <= value.now_ms
            {
                return Err(Error::MalformedBundle);
            }
        }
        proto::client_command::Body::RevokeGroupInvite(value) => {
            check_exact_identity(&value.inbox_address)?
        }
        proto::client_command::Body::StartGroupInviteJoin(value) => {
            check_bytes(
                value.ticket.len(),
                MAX_GROUP_INVITE_TICKET_BYTES,
                "invite ticket bytes",
            )?;
            if value.now_ms < 0 {
                return Err(Error::MalformedBundle);
            }
        }
        proto::client_command::Body::ApplyGroupInviteInboxEnvelope(value) => {
            check_exact_identity(&value.inbox_address)?;
            check_bytes(
                value.ciphertext.len(),
                MAX_GROUP_INVITE_CIPHERTEXT_BYTES,
                "invite ciphertext bytes",
            )?;
            if value.now_ms < 0 {
                return Err(Error::MalformedBundle);
            }
        }
        proto::client_command::Body::DecideGroupInviteRequest(value) => {
            check_exact_identity(&value.inbox_address)?;
            check_exact_group_id(&value.request_id)?;
            if value.now_ms < 0 {
                return Err(Error::MalformedBundle);
            }
        }
        proto::client_command::Body::ApplyGroupInviteReply(value) => {
            check_exact_identity(&value.reply_address)?;
            check_bytes(
                value.ciphertext.len(),
                MAX_GROUP_INVITE_REPLY_BYTES,
                "invite reply ciphertext bytes",
            )?;
            if value.now_ms < 0 {
                return Err(Error::MalformedBundle);
            }
        }
        proto::client_command::Body::RefreshGroupInvites(value) => {
            if value.now_ms <= 0 {
                return Err(Error::MalformedBundle);
            }
        }
        proto::client_command::Body::CreateGroup(create) => {
            check_bytes(create.name.len(), MAX_GROUP_NAME_BYTES, "group name")?;
            check_count(
                create.member_identities.len(),
                MAX_GROUP_MEMBERS - 1,
                "group members",
            )?;
            check_bytes(create.relay_url.len(), MAX_RELAY_URL_BYTES, "relay url")?;
            if create.coordinator_public_key.len() != IDENTITY_KEY_BYTES {
                return Err(Error::InvalidKey);
            }
            for identity in &create.member_identities {
                if identity.len() != IDENTITY_KEY_BYTES {
                    return Err(Error::InvalidKey);
                }
            }
        }
        proto::client_command::Body::SendGroupReaction(send) => {
            check_exact_group_id(&send.group_id)?;
            check_bytes(send.reaction.len(), MAX_REACTION_BYTES, "group reaction")?;
            check_bytes(
                send.target_message_id.len(),
                MAX_STABLE_ID_BYTES,
                "reaction target id",
            )?;
        }
        proto::client_command::Body::SendGroupMessage(send) => {
            check_exact_group_id(&send.group_id)?;
            check_bytes(send.message_id.len(), MAX_STABLE_ID_BYTES, "message id")?;
            check_bytes(
                send.body.len(),
                MAX_GROUP_APPLICATION_BYTES,
                "group application bytes",
            )?;
            check_bytes(
                send.reply_to_message_id.len(),
                MAX_STABLE_ID_BYTES,
                "reply id",
            )?;
            if send.body.is_empty() && send.attachments.is_empty() {
                return Err(Error::MalformedBundle);
            }
            crate::attachment::parse_attachments(&send.attachments)?;
            if let Some(preview) = &send.link_preview {
                let text = std::str::from_utf8(&send.body).map_err(|_| Error::MalformedBundle)?;
                validate_link_preview(preview, text, &send.attachments)?;
            }
        }
        proto::client_command::Body::ApplyInbound(inbound) => {
            if inbound.now_ms < 0 {
                return Err(Error::MalformedBundle);
            }
            check_bytes(
                inbound.payload.len(),
                MAX_MLS_OBJECT_BYTES,
                "inbound object bytes",
            )?;
            check_bytes(
                inbound.request_id.len(),
                MAX_STABLE_ID_BYTES,
                "inbound request id",
            )?;
            let kind =
                proto::OutboundKind::try_from(inbound.kind).map_err(|_| Error::MalformedBundle)?;
            if inbound.request_id.is_empty()
                || !matches!(
                    kind,
                    proto::OutboundKind::Pairwise
                        | proto::OutboundKind::GroupJoinRequest
                        | proto::OutboundKind::GroupJoinMaterial
                        | proto::OutboundKind::GroupWelcome
                        | proto::OutboundKind::GroupMessage
                        | proto::OutboundKind::GroupCoordinator
                )
            {
                return Err(Error::MalformedBundle);
            }
        }
        proto::client_command::Body::ChangeGroupPolicy(change) => {
            check_exact_group_id(&change.group_id)?;
            if !change.subject_identity.is_empty()
                && change.subject_identity.len() != IDENTITY_KEY_BYTES
            {
                return Err(Error::InvalidKey);
            }
            check_bytes(
                change.string_value.len(),
                MAX_POLICY_STRING_BYTES,
                "policy string",
            )?;
        }
        proto::client_command::Body::FlushGroupAcknowledgements(flush) => {
            if !flush.group_id.is_empty() {
                check_exact_group_id(&flush.group_id)?;
            }
        }
        proto::client_command::Body::AcknowledgeEffects(acknowledgement) => {
            check_count(
                acknowledgement.outbound_item_ids.len(),
                MAX_PENDING_OUTBOUND_ENTRIES,
                "acknowledged outbound items",
            )?;
            check_count(
                acknowledgement.event_ids.len(),
                MAX_PENDING_OUTBOUND_ENTRIES,
                "acknowledged events",
            )?;
            for id in acknowledgement
                .outbound_item_ids
                .iter()
                .chain(&acknowledgement.event_ids)
            {
                if id.is_empty() {
                    return Err(Error::MalformedBundle);
                }
                check_bytes(id.len(), MAX_STABLE_ID_BYTES, "effect id")?;
            }
        }
        proto::client_command::Body::ConfirmGroupRelayAuthorization(confirmation) => {
            check_exact_group_id(&confirmation.group_id)?;
            if confirmation.capability_id.len() != 32 {
                return Err(Error::InvalidKey);
            }
        }
        proto::client_command::Body::RecoverGroup(recovery) => {
            check_bytes(
                recovery.recovery_certificate.len(),
                MAX_MLS_OBJECT_BYTES,
                "group recovery certificate bytes",
            )?;
            if recovery.recovery_certificate.is_empty() {
                return Err(Error::MalformedBundle);
            }
        }
        proto::client_command::Body::BeginGroupRecovery(recovery) => {
            check_exact_group_id(&recovery.group_id)?;
            check_bytes(
                recovery.replacement_relay_url.len(),
                MAX_RELAY_URL_BYTES,
                "replacement relay url",
            )?;
            if recovery.replacement_coordination_id.len() != 32
                || recovery.replacement_coordinator_public_key.len() != IDENTITY_KEY_BYTES
            {
                return Err(Error::InvalidKey);
            }
        }
        proto::client_command::Body::SendDirectApplication(send) => {
            if send.recipient_member_id.len() != MEMBER_ID_BYTES {
                return Err(Error::InvalidKey);
            }
            validate_direct_application(send.application.as_ref().ok_or(Error::MalformedBundle)?)?;
            check_bytes(
                send.sender_contact_card.len(),
                MAX_CONTACT_CARD_BYTES,
                "sender contact card",
            )?;
            if !send.sender_contact_card.is_empty()
                && !matches!(
                    send.application
                        .as_ref()
                        .and_then(|application| application.body.as_ref()),
                    Some(proto::direct_application::Body::Message(_))
                )
            {
                return Err(Error::MalformedBundle);
            }
        }
        proto::client_command::Body::RegisterPairwiseContact(register) => {
            check_bytes(
                register.contact_card.len(),
                MAX_CONTACT_CARD_BYTES,
                "contact card bytes",
            )?;
            check_bytes(register.relay_url.len(), MAX_RELAY_URL_BYTES, "relay url")?;
            check_count(
                register.own_relay_urls.len(),
                MAX_DIRECT_RELAY_URLS,
                "own relay urls",
            )?;
            if !register
                .own_relay_urls
                .iter()
                .all(|url| crate::identity::is_relay_url(url))
            {
                return Err(Error::MalformedBundle);
            }
            if register.contact_card.is_empty() {
                return Err(Error::MalformedBundle);
            }
            match proto::PairwiseRelationship::try_from(register.relationship)
                .map_err(|_| Error::MalformedBundle)?
            {
                proto::PairwiseRelationship::Contact
                | proto::PairwiseRelationship::OutgoingRequest => {}
                proto::PairwiseRelationship::Unspecified
                | proto::PairwiseRelationship::IncomingRequest => {
                    return Err(Error::MalformedBundle);
                }
            }
        }
        proto::client_command::Body::SetPairwiseRelationship(set) => {
            if set.member_id.len() != MEMBER_ID_BYTES {
                return Err(Error::InvalidKey);
            }
            match proto::PairwiseRelationship::try_from(set.relationship)
                .map_err(|_| Error::MalformedBundle)?
            {
                proto::PairwiseRelationship::Contact
                | proto::PairwiseRelationship::OutgoingRequest => {}
                proto::PairwiseRelationship::Unspecified
                | proto::PairwiseRelationship::IncomingRequest => {
                    return Err(Error::MalformedBundle);
                }
            }
        }
        proto::client_command::Body::RemovePairwiseContact(remove) => {
            if remove.member_id.len() != MEMBER_ID_BYTES {
                return Err(Error::InvalidKey);
            }
        }
        proto::client_command::Body::UnblockPairwiseContact(unblock) => {
            if unblock.member_id.len() != MEMBER_ID_BYTES {
                return Err(Error::InvalidKey);
            }
        }
        proto::client_command::Body::RefuseGroupCommit(refusal) => {
            check_exact_group_id(&refusal.group_id)?;
            check_exact_group_id(&refusal.signer_id)?;
        }
        proto::client_command::Body::UpgradeGroup(start) => {
            check_exact_group_id(&start.group_id)?;
            check_exact_identity(&start.coordinator_public_key)?;
        }
        proto::client_command::Body::CancelGroupUpgrade(cancel) => {
            check_exact_group_id(&cancel.group_id)?
        }
        proto::client_command::Body::CloseFormerGroupMailbox(close) => {
            check_exact_group_id(&close.group_id)?;
            check_exact_group_id(&close.coordination_id)?;
        }
        proto::client_command::Body::SyncGroupDevices(sync) => {
            check_exact_group_id(&sync.group_id)?;
            PersonId::from_bytes(&sync.person_id)?;
            person::check_relays(&sync.own_relay_urls)?;
            if sync.now_ms < 0 {
                return Err(Error::MalformedBundle);
            }
        }
        body @ (proto::client_command::Body::SetOwnAccount(_)
        | proto::client_command::Body::ApplyDeviceList(_)
        | proto::client_command::Body::SendToPerson(_)
        | proto::client_command::Body::AddPerson(_)
        | proto::client_command::Body::RemovePerson(_)
        | proto::client_command::Body::UnblockPerson(_)
        | proto::client_command::Body::RejectDevice(_)
        | proto::client_command::Body::TellOwnDevices(_)
        | proto::client_command::Body::TellDeviceOfHistory(_)
        | proto::client_command::Body::WithdrawHistoryNotes(_)) => {
            person::validate_person_command(body)?
        }
        body @ (proto::client_command::Body::TellLinkingDevice(_)
        | proto::client_command::Body::ConsentToLink(_)
        | proto::client_command::Body::WithdrawLinkConsent(_)
        | proto::client_command::Body::LinkDevice(_)
        | proto::client_command::Body::UnlinkDevice(_)
        | proto::client_command::Body::SetLinkedCard(_)) => {
            linked_devices::validate_link_command(body)?
        }
        proto::client_command::Body::SendPairwiseControl(send) => {
            if send.recipient_identity.len() != IDENTITY_KEY_BYTES {
                return Err(Error::InvalidKey);
            }
            let kind = proto::OutboundKind::try_from(send.content_kind)
                .map_err(|_| Error::MalformedBundle)?;
            if !matches!(
                kind,
                proto::OutboundKind::GroupJoinRequest
                    | proto::OutboundKind::GroupJoinMaterial
                    | proto::OutboundKind::GroupWelcome
            ) {
                return Err(Error::MalformedBundle);
            }
            check_bytes(
                send.payload.len(),
                MAX_MLS_OBJECT_BYTES,
                "pairwise control payload",
            )?;
            if send.payload.is_empty() {
                return Err(Error::MalformedBundle);
            }
        }
    }
    Ok(())
}

fn check_exact_identity(bytes: &[u8]) -> Result<(), Error> {
    if bytes.len() == IDENTITY_KEY_BYTES {
        Ok(())
    } else {
        Err(Error::MalformedBundle)
    }
}

/// A group message id as hosts name it: 32 lowercase hex digits.
fn check_group_message_id(id: &str) -> Result<(), Error> {
    if id.len() == 2 * crate::group::GROUP_MESSAGE_ID_BYTES
        && id
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
    {
        Ok(())
    } else {
        Err(Error::MalformedBundle)
    }
}

fn check_exact_group_id(bytes: &[u8]) -> Result<(), Error> {
    if bytes.len() == GROUP_ID_BYTES {
        Ok(())
    } else {
        Err(Error::MalformedBundle)
    }
}

fn check_bytes(actual: usize, maximum: usize, label: &'static str) -> Result<(), Error> {
    if actual <= maximum {
        Ok(())
    } else {
        Err(Error::ResourceLimit(label))
    }
}

fn check_count(actual: usize, maximum: usize, label: &'static str) -> Result<(), Error> {
    check_bytes(actual, maximum, label)
}

pub(crate) fn fixed<const N: usize, E>(bytes: &[u8], error: E) -> Result<[u8; N], E> {
    bytes.try_into().map_err(|_| error)
}

pub(crate) fn decode_bounded<M: Message + Default, E>(
    bytes: &[u8],
    maximum: usize,
    too_large: E,
    malformed: E,
) -> Result<M, E> {
    if bytes.len() > maximum {
        return Err(too_large);
    }
    M::decode(bytes).map_err(|_| malformed)
}

pub(crate) fn check_version(kind: &'static str, version: u32, expected: u32) -> Result<(), Error> {
    if version == expected {
        Ok(())
    } else {
        Err(Error::UnsupportedVersion { kind, version })
    }
}

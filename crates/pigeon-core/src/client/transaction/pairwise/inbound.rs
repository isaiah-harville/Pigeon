use prost::Message;

use super::contacts::{group_id, is_blocked};
use super::outbound::drop_superseded_openings;
use super::requests::admit_requester;
use super::{
    chat_of, contact_position, derived_item_id, envelope_item, local_member, pairwise_relationship,
    with_mls,
};
use crate::client::transaction::PigeonClient;
use crate::client::transaction::persons::{Notices, ReceivedHeader, blocked_person_of};
use crate::identity::{ContactCard, IdentityPurpose, MemberId, is_relay_url, mailbox_address};
use crate::pairwise::{PairwiseWelcome, PeerKeyPackage};
use crate::storage::{MlsScope, StateStore, holds_group};
use crate::wire::{
    MAX_DIRECT_RELAY_URLS, PAIRWISE_PAYLOAD_VERSION, PROTOCOL_VERSION, decode_bounded, proto,
    validate_device_note, validate_direct_application, validate_link_note,
};
use crate::{Error, SecureIdentity, pairwise};

/// An authenticated chat payload and what the transaction learned about it.
pub(in crate::client::transaction) struct InboundPayload {
    pub(in crate::client::transaction) payload: proto::PairwisePayload,
    pub(in crate::client::transaction) contact: usize,
    pub(in crate::client::transaction) admission: Admission,
}

/// What the relationship with a payload's sender lets it do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::client::transaction) enum Admission {
    Deliver,
    /// It waits for the user to make the sender a contact.
    Hold,
    /// It is live, or answers something this user cannot have sent.
    Drop,
}

/// What applying a pairwise envelope did.
pub(in crate::client::transaction) enum AppliedPairwise {
    /// A KeyPackage or Welcome changed chat state.
    ChatState,
    /// A blocked member's KeyPackage was dropped. It is not remembered as
    /// consumed, so the same KeyPackage counts once the member is unblocked.
    Blocked,
    Payload(Box<InboundPayload>),
}

impl<S: StateStore, I: SecureIdentity> PigeonClient<S, I> {
    /// Applies a pairwise envelope.
    pub(in crate::client::transaction) fn stage_apply_pairwise(
        &self,
        inbound: &proto::ApplyInbound,
        candidate: &mut proto::ClientCheckpoint,
        outbound: &mut Vec<proto::OutboundItem>,
        notices: &mut Notices,
    ) -> Result<AppliedPairwise, Error> {
        let envelope: proto::PairwiseEnvelope = decode_bounded(
            &inbound.payload,
            crate::MAX_MLS_OBJECT_BYTES,
            Error::ResourceLimit("pairwise envelope bytes"),
            Error::MalformedBundle,
        )?;
        if envelope.version != PROTOCOL_VERSION {
            return Err(Error::UnsupportedVersion {
                kind: "pairwise envelope",
                version: envelope.version,
            });
        }
        match envelope.body.ok_or(Error::MalformedBundle)? {
            proto::pairwise_envelope::Body::KeyPackage(request) => {
                match self.stage_receive_key_package(&request, candidate)? {
                    Some(items) => {
                        outbound.extend(items);
                        Ok(AppliedPairwise::ChatState)
                    }
                    None => Ok(AppliedPairwise::Blocked),
                }
            }
            proto::pairwise_envelope::Body::Welcome(welcome) => {
                outbound.extend(self.stage_receive_welcome(&welcome, candidate)?);
                Ok(AppliedPairwise::ChatState)
            }
            proto::pairwise_envelope::Body::Message(message) => {
                self.stage_receive_message(&message, inbound.now_ms, candidate, notices)
            }
            proto::pairwise_envelope::Body::Sealed(sealed) => {
                self.stage_receive_sealed(&sealed, inbound.now_ms, candidate, notices)
            }
        }
    }

    /// Opens or replaces the chat a peer's KeyPackage asks for. A sender who
    /// is not a contact becomes an incoming request. A KeyPackage no newer
    /// than the newest one seen from the sender is a replay and is refused.
    /// When both sides sent KeyPackages before either chat existed, the side
    /// with the lower member id creates the chat. The other sends its
    /// outstanding KeyPackage again and waits for the Welcome, so the chat
    /// opens even if the first copy never reached the peer. A blocked
    /// member's KeyPackage is dropped without a trace and returns `None`.
    fn stage_receive_key_package(
        &self,
        request: &proto::PairwiseKeyPackage,
        candidate: &mut proto::ClientCheckpoint,
    ) -> Result<Option<Vec<proto::OutboundItem>>, Error> {
        let local = local_member(&self.identity)?;
        let peer = PeerKeyPackage::parse(&request.key_package, local)?;
        if request.relay_urls.len() > MAX_DIRECT_RELAY_URLS
            || !request.relay_urls.iter().all(|url| is_relay_url(url))
        {
            return Err(Error::MalformedBundle);
        }
        let member = peer.member_id();
        if is_blocked(candidate, member) || blocked_person_of(candidate, member).is_some() {
            return Ok(None);
        }
        let index = match contact_position(candidate, &member) {
            Some(index) => index,
            None => admit_requester(peer.member_id(), request, candidate)?,
        };
        let contact = &mut candidate.pairwise_contacts[index];
        if peer.issued_at_ms() <= contact.key_package_floor
            || !(contact.identity.is_empty()
                || contact.identity.as_slice() == peer.root().as_slice())
        {
            return Err(Error::InvalidSignature);
        }
        contact.key_package_floor = peer.issued_at_ms();
        contact.identity = peer.root().to_vec();
        contact.mailbox_address = mailbox_address(&peer.root()).to_vec();
        if contact.relay_url.is_empty() {
            contact.relay_url = request.relay_urls.first().cloned().unwrap_or_default();
        }
        let crossing = contact.group_id.is_empty() && !contact.pending_key_package_ref.is_empty();
        let scope = chat_of(contact).and_key_packages();
        if crossing && local > member {
            return with_mls(candidate, scope, |storage, candidate| {
                Ok(Some(vec![self.stage_key_package_again(
                    storage,
                    candidate,
                    index,
                    &request.key_package,
                )?]))
            });
        }
        with_mls(candidate, scope, |storage, candidate| {
            let contact = &candidate.pairwise_contacts[index];
            if !contact.group_id.is_empty() {
                pairwise::delete(storage, group_id(&contact.group_id)?)?;
            }
            if !contact.pending_key_package_ref.is_empty() {
                pairwise::delete_key_package(storage, &contact.pending_key_package_ref)?;
            }
            let (chat, welcome) = pairwise::create(&self.identity, storage, &peer)?;
            drop_superseded_openings(candidate, index);
            let contact = &mut candidate.pairwise_contacts[index];
            contact.group_id = chat.as_bytes().to_vec();
            contact.pending_key_package_ref.clear();
            reset_seal(storage, contact)?;
            let welcome = envelope_item(
                derived_item_id("pairwise-welcome", chat.as_bytes()),
                contact,
                proto::pairwise_envelope::Body::Welcome(welcome),
            );
            let mut items = vec![self.quiet_for_own_device(candidate, index, welcome)?];
            items.extend(self.flush_queued(storage, candidate, index)?);
            Ok(Some(items))
        })
    }

    /// Joins the chat a Welcome opens. It must answer this client's
    /// outstanding KeyPackage, so a replayed Welcome is refused, and the
    /// creator's leaf must belong to the contact that KeyPackage was for.
    fn stage_receive_welcome(
        &self,
        bytes: &[u8],
        candidate: &mut proto::ClientCheckpoint,
    ) -> Result<Vec<proto::OutboundItem>, Error> {
        let welcome = PairwiseWelcome::parse(bytes)?;
        let index = candidate
            .pairwise_contacts
            .iter()
            .position(|contact| {
                !contact.pending_key_package_ref.is_empty()
                    && welcome.is_for(&contact.pending_key_package_ref)
            })
            .ok_or(Error::InvalidSignature)?;
        let peer = MemberId::from_bytes(&candidate.pairwise_contacts[index].member_id)?;
        let scope = MlsScope::groups([]).and_key_packages();
        with_mls(candidate, scope, |storage, candidate| {
            let joined = pairwise::join(&self.identity, storage, welcome, peer)?;
            if holds_group(&candidate.mls_states, joined.group_id.as_bytes()) {
                return Err(Error::InvalidSignature);
            }
            let contact = &mut candidate.pairwise_contacts[index];
            if !(contact.identity.is_empty()
                || contact.identity.as_slice() == joined.peer_root.as_slice())
            {
                return Err(Error::InvalidSignature);
            }
            contact.identity = joined.peer_root.to_vec();
            contact.mailbox_address = mailbox_address(&joined.peer_root).to_vec();
            contact.group_id = joined.group_id.as_bytes().to_vec();
            contact.pending_key_package_ref.clear();
            reset_seal(storage, contact)?;
            contact.key_package_floor = contact.key_package_floor.max(joined.peer_issued_at_ms);
            self.flush_queued(storage, candidate, index)
        })
    }

    /// Opens a sealed chat message by trying each chat's seal key, then
    /// receives the MLS message inside it. A chat from before sealing gets
    /// its key here, the first time a sealed message arrives.
    fn stage_receive_sealed(
        &self,
        sealed: &[u8],
        now_ms: i64,
        candidate: &mut proto::ClientCheckpoint,
        notices: &mut Notices,
    ) -> Result<AppliedPairwise, Error> {
        let own_mailbox = mailbox_address(&self.identity.ensure_public_key(IdentityPurpose::Root)?);
        let unsealed: Vec<_> = candidate
            .pairwise_contacts
            .iter()
            .filter(|contact| !contact.group_id.is_empty() && contact.seal_key.is_empty())
            .map(|contact| contact.group_id.as_slice())
            .collect();
        if !unsealed.is_empty() {
            let scope = MlsScope::groups(unsealed);
            with_mls(candidate, scope, |storage, candidate| {
                for contact in &mut candidate.pairwise_contacts {
                    if !contact.group_id.is_empty() && contact.seal_key.is_empty() {
                        contact.seal_key =
                            pairwise::seal_key(storage, group_id(&contact.group_id)?)?.to_vec();
                    }
                }
                Ok(())
            })?;
        }
        let (chat, message) = candidate
            .pairwise_contacts
            .iter()
            .filter(|contact| !contact.seal_key.is_empty())
            .find_map(|contact| {
                pairwise::open_sealed(&contact.seal_key, &own_mailbox, sealed)
                    .map(|message| (contact.group_id.clone(), message))
            })
            .ok_or(Error::InvalidKey)?;
        if pairwise::message_group_id(&message)? != chat {
            return Err(Error::InvalidSignature);
        }
        self.stage_receive_message(&message, now_ms, candidate, notices)
    }

    fn stage_receive_message(
        &self,
        message: &[u8],
        now_ms: i64,
        candidate: &mut proto::ClientCheckpoint,
        notices: &mut Notices,
    ) -> Result<AppliedPairwise, Error> {
        let chat = pairwise::message_group_id(message)?;
        let index = candidate
            .pairwise_contacts
            .iter()
            .position(|contact| !contact.group_id.is_empty() && contact.group_id == chat)
            .ok_or(Error::InvalidKey)?;
        let peer = MemberId::from_bytes(&candidate.pairwise_contacts[index].member_id)?;
        let scope = MlsScope::group(&chat);
        let plaintext = with_mls(candidate, scope, |storage, _| {
            pairwise::decrypt(storage, group_id(&chat)?, message, peer)
        })?;
        let payload = proto::PairwisePayload::decode(plaintext.as_slice())
            .map_err(|_| Error::MalformedBundle)?;
        if payload.version != PAIRWISE_PAYLOAD_VERSION {
            return Err(Error::UnsupportedVersion {
                kind: "pairwise payload",
                version: payload.version,
            });
        }
        if self.stage_receive_header(&peer, &payload, candidate, notices)?
            == ReceivedHeader::Blocked
        {
            return Ok(AppliedPairwise::ChatState);
        }
        let index = contact_position(candidate, &peer).ok_or(Error::InvalidSignature)?;
        candidate.pairwise_contacts[index].peer_accepts_sealed |= payload.accepts_sealed;
        if let Some(held) = &payload.linked_devices_held {
            self.stage_compare_links(index, held, now_ms, candidate)?;
        }
        match &payload.body {
            Some(proto::pairwise_payload::Body::LinkedDevices(said)) => {
                self.stage_hear_links(&peer, said, candidate, notices)?;
                return Ok(AppliedPairwise::ChatState);
            }
            Some(proto::pairwise_payload::Body::LinkNote(note)) => {
                validate_link_note(note)?;
                self.stage_receive_link_note(&peer, note, notices);
                return Ok(AppliedPairwise::ChatState);
            }
            _ => {}
        }
        let contact = &mut candidate.pairwise_contacts[index];
        let admission = admit_payload(contact, &payload, peer)?;
        Ok(AppliedPairwise::Payload(Box::new(InboundPayload {
            payload,
            contact: index,
            admission,
        })))
    }
}

/// Points a contact's seal key at its current chat. Whether the peer opens
/// sealed messages is learned again from its first payload in that chat.
fn reset_seal(
    storage: &crate::storage::TransactionalOpenMlsStorage,
    contact: &mut proto::StoredPairwiseContact,
) -> Result<(), Error> {
    contact.seal_key = pairwise::seal_key(storage, group_id(&contact.group_id)?)?.to_vec();
    contact.peer_accepts_sealed = false;
    contact.told_own_list.clear();
    contact.told_rejections.clear();
    Ok(())
}

/// Applies the message-request rules to an authenticated payload. A card rides
/// only on a message request's first message and must name the authenticated
/// sender.
///
/// Someone can hold this user's card and write before the user adds them. The
/// user sees one introduction from a stranger, so anything else waits, group
/// controls included: a contact may ask this client to join a group, and a
/// stranger may not, so the ask waits for the same consent.
fn admit_payload(
    contact: &mut proto::StoredPairwiseContact,
    payload: &proto::PairwisePayload,
    sender: MemberId,
) -> Result<Admission, Error> {
    use proto::direct_application::Body;
    let relationship = pairwise_relationship(contact)?;
    let application = match payload.body.as_ref().ok_or(Error::MalformedBundle)? {
        body @ (proto::pairwise_payload::Body::GroupControl(_)
        | proto::pairwise_payload::Body::DeviceNote(_)) => {
            if let proto::pairwise_payload::Body::DeviceNote(note) = body {
                validate_device_note(note)?;
            }
            if !payload.sender_contact_card.is_empty() {
                return Err(Error::InvalidSignature);
            }
            return Ok(in_turn(contact, relationship));
        }
        proto::pairwise_payload::Body::DirectApplication(application) => application,
        proto::pairwise_payload::Body::LinkedDevices(_)
        | proto::pairwise_payload::Body::LinkNote(_) => return Err(Error::MalformedBundle),
    };
    validate_direct_application(application)?;
    let is_message = matches!(application.body, Some(Body::Message(_)));
    if !payload.sender_contact_card.is_empty()
        && (!is_message || ContactCard::decode(&payload.sender_contact_card)?.member_id() != sender)
    {
        return Err(Error::InvalidSignature);
    }
    if let Some(Body::ContactCardUpdate(update)) = &application.body
        && ContactCard::decode(&update.contact_card)?.member_id() != sender
    {
        return Err(Error::InvalidSignature);
    }
    match (relationship, application.body.as_ref()) {
        (proto::PairwiseRelationship::Contact, Some(Body::Typing(_))) => Ok(Admission::Deliver),
        (
            proto::PairwiseRelationship::OutgoingRequest | proto::PairwiseRelationship::Contact,
            Some(Body::Acknowledgement(_)),
        ) => Ok(Admission::Deliver),
        (proto::PairwiseRelationship::IncomingRequest, Some(Body::Message(_)))
            if !contact.introduction_received && !payload.sender_contact_card.is_empty() =>
        {
            contact.introduction_received = true;
            Ok(Admission::Deliver)
        }
        (
            proto::PairwiseRelationship::IncomingRequest
            | proto::PairwiseRelationship::OutgoingRequest,
            Some(Body::Acknowledgement(_) | Body::ReadReceipt(_) | Body::Typing(_)),
        ) => Ok(Admission::Drop),
        (
            proto::PairwiseRelationship::OutgoingRequest,
            Some(Body::ContactAcceptance(_) | Body::Message(_)),
        ) => {
            contact.relationship = proto::PairwiseRelationship::Contact as i32;
            contact.introduction_sent = false;
            if is_message {
                contact.introduction_received = false;
            }
            Ok(in_turn(contact, proto::PairwiseRelationship::Contact))
        }
        _ => Ok(in_turn(contact, relationship)),
    }
}

/// Holds a payload whose sender is not a contact, or that would overtake one
/// already held.
fn in_turn(
    contact: &proto::StoredPairwiseContact,
    relationship: proto::PairwiseRelationship,
) -> Admission {
    if relationship == proto::PairwiseRelationship::Contact && contact.held_payloads.is_empty() {
        Admission::Deliver
    } else {
        Admission::Hold
    }
}

pub(in crate::client::transaction) fn is_addressed_group_control(kind: i32) -> bool {
    matches!(
        proto::OutboundKind::try_from(kind),
        Ok(proto::OutboundKind::GroupJoinRequest
            | proto::OutboundKind::GroupJoinMaterial
            | proto::OutboundKind::GroupWelcome)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card_naming(member: [u8; 48]) -> Vec<u8> {
        proto::ContactCard {
            version: 4,
            name: "Bob".into(),
            relay_urls: vec!["wss://new.relay.example/ws".into()],
            member_id: member.to_vec(),
            mailbox_address: vec![1; 32],
        }
        .encode_to_vec()
    }

    fn card_update(card: Vec<u8>) -> proto::PairwisePayload {
        proto::PairwisePayload {
            version: PAIRWISE_PAYLOAD_VERSION,
            accepts_sealed: true,
            body: Some(proto::pairwise_payload::Body::DirectApplication(
                proto::DirectApplication {
                    application_id: "move".into(),
                    body: Some(proto::direct_application::Body::ContactCardUpdate(
                        proto::DirectContactCardUpdate {
                            contact_card: card,
                            issued_at_ms: 1,
                        },
                    )),
                },
            )),
            ..Default::default()
        }
    }

    fn contact(relationship: proto::PairwiseRelationship) -> proto::StoredPairwiseContact {
        proto::StoredPairwiseContact {
            relationship: relationship as i32,
            ..Default::default()
        }
    }

    #[test]
    fn a_card_update_naming_the_sender_reaches_a_contact() {
        let sender = MemberId::from_bytes(&[2; 48]).unwrap();
        let mut stored = contact(proto::PairwiseRelationship::Contact);
        let admission =
            admit_payload(&mut stored, &card_update(card_naming([2; 48])), sender).unwrap();
        assert_eq!(admission, Admission::Deliver);
    }

    #[test]
    fn a_card_update_naming_anyone_but_the_sender_is_refused() {
        let sender = MemberId::from_bytes(&[2; 48]).unwrap();
        let mut stored = contact(proto::PairwiseRelationship::Contact);
        let refused = admit_payload(&mut stored, &card_update(card_naming([3; 48])), sender);
        assert!(matches!(refused, Err(Error::InvalidSignature)));
    }

    #[test]
    fn a_card_update_from_a_message_request_waits() {
        let sender = MemberId::from_bytes(&[2; 48]).unwrap();
        for relationship in [
            proto::PairwiseRelationship::IncomingRequest,
            proto::PairwiseRelationship::OutgoingRequest,
        ] {
            let mut stored = contact(relationship);
            let admission =
                admit_payload(&mut stored, &card_update(card_naming([2; 48])), sender).unwrap();
            assert_eq!(admission, Admission::Hold, "{relationship:?}");
        }
    }
}

use prost::Message;

use super::contacts::{group_id, is_blocked, take_retired_floor};
use super::{
    contact_index, derived_item_id, envelope_item, local_member, pairwise_relationship, with_mls,
};
use crate::client::transaction::PigeonClient;
use crate::identity::{ContactCard, IdentityPurpose, MemberId, is_relay_url, mailbox_address};
use crate::pairwise::{PairwiseWelcome, PeerKeyPackage};
use crate::storage::StateStore;
use crate::wire::{
    MAX_DIRECT_RELAY_URLS, MAX_INCOMING_MESSAGE_REQUESTS, PAIRWISE_PAYLOAD_VERSION,
    PROTOCOL_VERSION, decode_bounded, proto,
};
use crate::{Error, SecureIdentity, pairwise};

/// An authenticated chat payload and what the transaction learned about it.
pub(in crate::client::transaction) struct InboundPayload {
    pub(in crate::client::transaction) payload: proto::PairwisePayload,
    pub(in crate::client::transaction) contact: usize,
    pub(in crate::client::transaction) suppress_direct_event: bool,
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
            proto::pairwise_envelope::Body::Message(message) => self
                .stage_receive_message(&message, candidate)
                .map(|payload| AppliedPairwise::Payload(Box::new(payload))),
            proto::pairwise_envelope::Body::Sealed(sealed) => self
                .stage_receive_sealed(&sealed, candidate)
                .map(|payload| AppliedPairwise::Payload(Box::new(payload))),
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
        if is_blocked(candidate, member) {
            return Ok(None);
        }
        let index = match contact_index(candidate, &member) {
            Some(index) => index,
            None => self.admit_requester(&peer, request, candidate)?,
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
        if crossing && local > member {
            return with_mls(candidate, |storage, candidate| {
                Ok(Some(vec![self.stage_key_package_again(
                    storage,
                    candidate,
                    index,
                    &request.key_package,
                )?]))
            });
        }
        with_mls(candidate, |storage, candidate| {
            let contact = &mut candidate.pairwise_contacts[index];
            if !contact.group_id.is_empty() {
                pairwise::delete(storage, group_id(&contact.group_id)?)?;
            }
            if !contact.pending_key_package_ref.is_empty() {
                pairwise::delete_key_package(storage, &contact.pending_key_package_ref)?;
            }
            let (chat, welcome) = pairwise::create(&self.identity, storage, &peer)?;
            contact.group_id = chat.as_bytes().to_vec();
            contact.pending_key_package_ref.clear();
            reset_seal(storage, contact)?;
            let mut items = vec![envelope_item(
                derived_item_id("pairwise-welcome", chat.as_bytes()),
                contact,
                proto::pairwise_envelope::Body::Welcome(welcome),
                false,
            )];
            items.extend(self.flush_queued(storage, candidate, index)?);
            Ok(Some(items))
        })
    }

    fn admit_requester(
        &self,
        peer: &PeerKeyPackage,
        request: &proto::PairwiseKeyPackage,
        candidate: &mut proto::ClientCheckpoint,
    ) -> Result<usize, Error> {
        let incoming = candidate
            .pairwise_contacts
            .iter()
            .filter(|contact| {
                contact.relationship == proto::PairwiseRelationship::IncomingRequest as i32
            })
            .count();
        if incoming >= MAX_INCOMING_MESSAGE_REQUESTS {
            return Err(Error::ResourceLimit("incoming message requests"));
        }
        let key_package_floor = take_retired_floor(candidate, peer.member_id());
        candidate
            .pairwise_contacts
            .push(proto::StoredPairwiseContact {
                member_id: peer.member_id().as_bytes().to_vec(),
                relay_url: request.relay_urls.first().cloned().unwrap_or_default(),
                relationship: proto::PairwiseRelationship::IncomingRequest as i32,
                key_package_floor,
                ..Default::default()
            });
        Ok(candidate.pairwise_contacts.len() - 1)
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
        with_mls(candidate, |storage, candidate| {
            let joined = pairwise::join(&self.identity, storage, welcome, peer)?;
            if candidate
                .pairwise_contacts
                .iter()
                .any(|contact| contact.group_id.as_slice() == joined.group_id.as_bytes())
            {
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
        candidate: &mut proto::ClientCheckpoint,
    ) -> Result<InboundPayload, Error> {
        let own_mailbox = mailbox_address(&self.identity.ensure_public_key(IdentityPurpose::Root)?);
        if candidate
            .pairwise_contacts
            .iter()
            .any(|contact| !contact.group_id.is_empty() && contact.seal_key.is_empty())
        {
            with_mls(candidate, |storage, candidate| {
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
        self.stage_receive_message(&message, candidate)
    }

    fn stage_receive_message(
        &self,
        message: &[u8],
        candidate: &mut proto::ClientCheckpoint,
    ) -> Result<InboundPayload, Error> {
        let chat = pairwise::message_group_id(message)?;
        let index = candidate
            .pairwise_contacts
            .iter()
            .position(|contact| !contact.group_id.is_empty() && contact.group_id == chat)
            .ok_or(Error::InvalidKey)?;
        let peer = MemberId::from_bytes(&candidate.pairwise_contacts[index].member_id)?;
        let plaintext = with_mls(candidate, |storage, _| {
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
        let contact = &mut candidate.pairwise_contacts[index];
        let suppress_direct_event = admit_payload(contact, &payload, peer)?;
        contact.peer_accepts_sealed |= payload.accepts_sealed;
        Ok(InboundPayload {
            payload,
            contact: index,
            suppress_direct_event,
        })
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
    Ok(())
}

/// Applies the message-request rules to an authenticated payload and returns
/// whether its event is suppressed. A card rides only on a message request's
/// first message and must name the authenticated sender.
fn admit_payload(
    contact: &mut proto::StoredPairwiseContact,
    payload: &proto::PairwisePayload,
    sender: MemberId,
) -> Result<bool, Error> {
    let relationship = pairwise_relationship(contact)?;
    let application = match payload.body.as_ref().ok_or(Error::MalformedBundle)? {
        proto::pairwise_payload::Body::GroupControl(_) => {
            if relationship != proto::PairwiseRelationship::Contact
                || !payload.sender_contact_card.is_empty()
            {
                return Err(Error::InvalidSignature);
            }
            return Ok(false);
        }
        proto::pairwise_payload::Body::DirectApplication(application) => application,
    };
    let is_message = matches!(
        application.body,
        Some(proto::direct_application::Body::Message(_))
    );
    if !payload.sender_contact_card.is_empty()
        && (!is_message || ContactCard::decode(&payload.sender_contact_card)?.member_id() != sender)
    {
        return Err(Error::InvalidSignature);
    }
    if let Some(proto::direct_application::Body::ContactCardUpdate(update)) = &application.body
        && ContactCard::decode(&update.contact_card)?.member_id() != sender
    {
        return Err(Error::InvalidSignature);
    }
    match relationship {
        proto::PairwiseRelationship::IncomingRequest => {
            if !is_message || contact.introduction_received {
                return Ok(true);
            }
            if payload.sender_contact_card.is_empty() {
                return Err(Error::InvalidSignature);
            }
            contact.introduction_received = true;
            Ok(false)
        }
        proto::PairwiseRelationship::OutgoingRequest => match application.body.as_ref() {
            Some(proto::direct_application::Body::Acknowledgement(_)) => Ok(false),
            Some(proto::direct_application::Body::ContactAcceptance(_)) => {
                contact.relationship = proto::PairwiseRelationship::Contact as i32;
                contact.introduction_sent = false;
                Ok(false)
            }
            // A message from the peer is acceptance: both sides chose to
            // message each other, so neither waits on an explicit acceptance.
            Some(proto::direct_application::Body::Message(_)) => {
                contact.relationship = proto::PairwiseRelationship::Contact as i32;
                contact.introduction_sent = false;
                contact.introduction_received = false;
                Ok(false)
            }
            _ => Ok(true),
        },
        proto::PairwiseRelationship::Contact => Ok(false),
        proto::PairwiseRelationship::Unspecified => Err(Error::Serialization),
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
            sender_contact_card: Vec::new(),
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
        let suppressed =
            admit_payload(&mut stored, &card_update(card_naming([2; 48])), sender).unwrap();
        assert!(!suppressed);
    }

    #[test]
    fn a_card_update_naming_anyone_but_the_sender_is_refused() {
        let sender = MemberId::from_bytes(&[2; 48]).unwrap();
        let mut stored = contact(proto::PairwiseRelationship::Contact);
        let refused = admit_payload(&mut stored, &card_update(card_naming([3; 48])), sender);
        assert!(matches!(refused, Err(Error::InvalidSignature)));
    }

    #[test]
    fn a_card_update_from_a_message_request_is_suppressed() {
        let sender = MemberId::from_bytes(&[2; 48]).unwrap();
        for relationship in [
            proto::PairwiseRelationship::IncomingRequest,
            proto::PairwiseRelationship::OutgoingRequest,
        ] {
            let mut stored = contact(relationship);
            let suppressed =
                admit_payload(&mut stored, &card_update(card_naming([2; 48])), sender).unwrap();
            assert!(suppressed, "{relationship:?}");
        }
    }
}

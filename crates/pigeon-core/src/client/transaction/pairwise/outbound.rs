use prost::Message;

use super::contacts::{claims_anothers_mailbox, group_id};
use super::inbound::is_addressed_group_control;
use super::payload::{
    direct_application_payload, group_control, is_receipt, is_written_by_user, payload_delivery,
};
use super::{
    MAX_QUEUED_PAYLOADS, chat_of, contact_position, derived_item_id, envelope_item, local_member,
    pairwise_relationship, with_mls,
};
use crate::client::transaction::PigeonClient;
use crate::client::transaction::persons::{CopyFor, address, own_account};
use crate::client::{ClientOutput, OutboundItem};
use crate::identity::{ContactCard, MemberId, SigningPublicKey, is_relay_url};
use crate::storage::{MlsScope, StateStore, TransactionalOpenMlsStorage};
use crate::wire::{MAX_PENDING_EFFECT_BYTES, MAX_PENDING_OUTBOUND_ENTRIES, proto};
use crate::{Error, SecureIdentity, pairwise};

/// Undelivered items one contact may have before receipts to them are dropped.
const MAX_PENDING_BEFORE_RECEIPTS_DROP: usize = 128;
/// Undelivered items one contact may have before what the user writes to them is
/// refused: a quarter of what all chats share.
const MAX_PENDING_PER_CONTACT: usize = MAX_PENDING_OUTBOUND_ENTRIES / 4;
const MAX_PENDING_BYTES_PER_CONTACT: usize = MAX_PENDING_EFFECT_BYTES / 4;

impl<S: StateStore, I: SecureIdentity> PigeonClient<S, I> {
    pub(in crate::client::transaction) fn stage_send_pairwise_control(
        &self,
        command_id: &str,
        send: &proto::SendPairwiseControl,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
    ) -> Result<(), Error> {
        let recipient = SigningPublicKey::from_bytes(&send.recipient_identity)?;
        let index = contact_by_identity(candidate, recipient).ok_or(Error::InvalidKey)?;
        let items = self.stage_pairwise_payload(
            command_id,
            index,
            group_control(send.content_kind, send.payload.clone())?,
            candidate,
        )?;
        output
            .outbound
            .extend(items.into_iter().map(|inner| OutboundItem { inner }));
        Ok(())
    }

    pub(in crate::client::transaction) fn stage_send_direct_application(
        &self,
        send: &proto::SendDirectApplication,
        candidate: &mut proto::ClientCheckpoint,
    ) -> Result<Vec<proto::OutboundItem>, Error> {
        let recipient = MemberId::from_bytes(&send.recipient_member_id)?;
        let application = send.application.clone().ok_or(Error::MalformedBundle)?;
        let index = contact_position(candidate, &recipient).ok_or(Error::InvalidKey)?;
        let contact = &candidate.pairwise_contacts[index];
        let relationship = pairwise_relationship(contact)?;
        let is_message = matches!(
            application.body,
            Some(proto::direct_application::Body::Message(_))
        );
        let is_acknowledgement = matches!(
            application.body,
            Some(proto::direct_application::Body::Acknowledgement(_))
        );
        let introduces_linked_device =
            is_message && own_account(candidate)?.is_some_and(|account| account.is_linked());
        let card = &send.sender_contact_card;
        let permitted = match relationship {
            proto::PairwiseRelationship::Contact => card.is_empty() || introduces_linked_device,
            proto::PairwiseRelationship::OutgoingRequest => {
                !card.is_empty() && !contact.introduction_sent && is_message
            }
            proto::PairwiseRelationship::IncomingRequest => is_acknowledgement && card.is_empty(),
            proto::PairwiseRelationship::Unspecified => false,
        };
        if !permitted {
            return Err(Error::InvalidSignature);
        }
        if !card.is_empty()
            && ContactCard::decode(card)?.member_id() != local_member(&self.identity)?
        {
            return Err(Error::InvalidSignature);
        }
        if let Some(proto::direct_application::Body::ContactCardUpdate(update)) = &application.body
            && (relationship != proto::PairwiseRelationship::Contact
                || ContactCard::decode(&update.contact_card)?.member_id()
                    != local_member(&self.identity)?)
        {
            return Err(Error::InvalidSignature);
        }
        if is_receipt(&application) && holds_pending_share(candidate, index) {
            return Ok(Vec::new());
        }
        if is_written_by_user(&application) && holds_pending_limit(candidate, index) {
            return Err(Error::ClientFull("undelivered messages to this contact"));
        }
        let item_id = application.application_id.clone();
        let knows_this_device = relationship == proto::PairwiseRelationship::Contact
            && candidate.pairwise_contacts[index].peer_accepts_sealed;
        let card = if knows_this_device {
            Vec::new()
        } else {
            card.clone()
        };
        let payload = direct_application_payload(application, card);
        let items = self.stage_pairwise_payload(&item_id, index, payload, candidate)?;
        if relationship == proto::PairwiseRelationship::OutgoingRequest {
            candidate.pairwise_contacts[index].introduction_sent = true;
        }
        Ok(items)
    }

    /// Wraps group controls addressed to a contact's root key in their chat.
    /// Commands refuse to address a non-contact, so a control with no chat
    /// comes from a contact removed mid-flow or an older checkpoint. It can
    /// never be delivered and is dropped, not kept against the effect budget.
    pub(in crate::client::transaction) fn stage_wrap_addressed_controls(
        &self,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
    ) -> Result<(), Error> {
        let pending = std::mem::take(&mut candidate.pending_outbound);
        let mut kept = Vec::with_capacity(pending.len());
        for item in pending {
            match self.wrap_addressed_control(item, candidate)? {
                Wrapped::Unchanged(item) if is_addressed_group_control(item.kind) => {
                    drop_undeliverable(candidate, &item);
                }
                Wrapped::Unchanged(item) => kept.push(item),
                Wrapped::Into(items) => kept.extend(items),
            }
        }
        candidate.pending_outbound = kept;

        for item in std::mem::take(&mut output.outbound) {
            match self.wrap_addressed_control(item.inner, candidate)? {
                Wrapped::Unchanged(inner) if is_addressed_group_control(inner.kind) => {
                    drop_undeliverable(candidate, &inner);
                }
                Wrapped::Unchanged(inner) => output.outbound.push(OutboundItem { inner }),
                Wrapped::Into(items) => output
                    .outbound
                    .extend(items.into_iter().map(|inner| OutboundItem { inner })),
            }
        }
        Ok(())
    }

    fn wrap_addressed_control(
        &self,
        item: proto::OutboundItem,
        candidate: &mut proto::ClientCheckpoint,
    ) -> Result<Wrapped, Error> {
        if !is_addressed_group_control(item.kind) {
            return Ok(Wrapped::Unchanged(item));
        }
        let Some(index) = SigningPublicKey::from_bytes(&item.destination)
            .ok()
            .and_then(|recipient| contact_by_identity(candidate, recipient))
        else {
            return Ok(Wrapped::Unchanged(item));
        };
        let payload = group_control(item.kind, item.payload)?;
        Ok(Wrapped::Into(self.stage_pairwise_payload(
            &item.item_id,
            index,
            payload,
            candidate,
        )?))
    }

    /// Encrypts `payload` in the contact's chat, or queues it until the chat
    /// exists. Queuing sends the contact a KeyPackage if none is outstanding.
    /// A live payload, typing, is never queued: with no chat it fails with
    /// [`Error::InvalidKey`], as for a member who is not a contact.
    pub(in crate::client::transaction) fn stage_pairwise_payload(
        &self,
        item_id: &str,
        index: usize,
        payload: proto::PairwisePayload,
        candidate: &mut proto::ClientCheckpoint,
    ) -> Result<Vec<proto::OutboundItem>, Error> {
        let payload = address(candidate, index, CopyFor::default(), payload)?;
        self.stage_addressed_payload(item_id, index, payload, candidate)
    }

    /// As [`Self::stage_pairwise_payload`], for a payload whose header is
    /// filled in.
    pub(in crate::client::transaction) fn stage_addressed_payload(
        &self,
        item_id: &str,
        index: usize,
        mut payload: proto::PairwisePayload,
        candidate: &mut proto::ClientCheckpoint,
    ) -> Result<Vec<proto::OutboundItem>, Error> {
        payload.linked_devices_held = self.links_held(candidate, index)?;
        let to_own_device =
            self.is_own_device(candidate, &candidate.pairwise_contacts[index].member_id)?;
        let delivery = payload_delivery(&payload, to_own_device);
        let contact = &mut candidate.pairwise_contacts[index];
        if contact.group_id.is_empty() {
            if delivery == proto::OutboundDelivery::Live {
                return Err(Error::InvalidKey);
            }
            let own = contact.queued.iter().filter(|q| q.waiting_id.is_empty());
            if own.count() >= MAX_QUEUED_PAYLOADS {
                return Err(Error::ClientFull("messages waiting for a chat to open"));
            }
            contact.queued.push(proto::QueuedPairwisePayload {
                item_id: item_id.to_owned(),
                payload: payload.encode_to_vec(),
                ..Default::default()
            });
            return self.stage_open_chat(index, candidate);
        }
        let chat = chat_of(contact);
        with_mls(candidate, chat, |storage, candidate| {
            let contact = &candidate.pairwise_contacts[index];
            self.encrypted_item(
                storage,
                contact,
                item_id,
                &payload.encode_to_vec(),
                delivery,
            )
        })
        .map(|item| vec![item])
    }

    pub(in crate::client::transaction) fn stage_open_chat(
        &self,
        index: usize,
        candidate: &mut proto::ClientCheckpoint,
    ) -> Result<Vec<proto::OutboundItem>, Error> {
        let contact = &candidate.pairwise_contacts[index];
        if !contact.group_id.is_empty() || !contact.pending_key_package_ref.is_empty() {
            return Ok(Vec::new());
        }
        with_mls(candidate, MlsScope::groups([]), |storage, candidate| {
            Ok(vec![self.stage_key_package(storage, candidate, index)?])
        })
    }

    /// Issues a KeyPackage for the contact at `index` and returns the item
    /// that delivers it to their mailbox.
    pub(super) fn stage_key_package(
        &self,
        storage: &TransactionalOpenMlsStorage,
        candidate: &mut proto::ClientCheckpoint,
        index: usize,
    ) -> Result<proto::OutboundItem, Error> {
        let contact = &mut candidate.pairwise_contacts[index];
        let peer = MemberId::from_bytes(&contact.member_id)?;
        let issued = pairwise::issue_key_package(&self.identity, storage, peer)?;
        contact.pending_key_package_ref = issued.reference.clone();
        drop_superseded_openings(candidate, index);
        let contact = &candidate.pairwise_contacts[index];
        let item = key_package_item(
            derived_item_id("pairwise-key-package", &issued.reference),
            contact,
            issued.tls_bytes,
        );
        self.quiet_for_own_device(candidate, index, item)
    }

    /// Sends the contact at `index` this client's outstanding KeyPackage
    /// again. `answering` is the crossing KeyPackage it answers, or the attempt
    /// it belongs to, and gives this copy its own item id. The peer may
    /// never have processed the first copy, for instance because it was
    /// blocked then. If the peer did, it ignores this copy as already
    /// consumed. An expired KeyPackage is replaced by a fresh one.
    pub(super) fn stage_key_package_again(
        &self,
        storage: &TransactionalOpenMlsStorage,
        candidate: &mut proto::ClientCheckpoint,
        index: usize,
        answering: &[u8],
    ) -> Result<proto::OutboundItem, Error> {
        let contact = &candidate.pairwise_contacts[index];
        let reference = contact.pending_key_package_ref.clone();
        let Some(tls_bytes) = pairwise::outstanding_key_package(storage, &reference)? else {
            pairwise::delete_key_package(storage, &reference)?;
            return self.stage_key_package(storage, candidate, index);
        };
        drop_superseded_openings(candidate, index);
        let contact = &candidate.pairwise_contacts[index];
        let item = key_package_item(
            derived_item_id(
                "pairwise-key-package-again",
                &[&reference, answering].concat(),
            ),
            contact,
            tls_bytes,
        );
        self.quiet_for_own_device(candidate, index, item)
    }

    /// Marks an object that opens a chat with one of the user's own devices,
    /// so the relay does not alert them about it.
    pub(super) fn quiet_for_own_device(
        &self,
        candidate: &proto::ClientCheckpoint,
        index: usize,
        item: proto::OutboundItem,
    ) -> Result<proto::OutboundItem, Error> {
        let member = &candidate.pairwise_contacts[index].member_id;
        if !self.is_own_device(candidate, member)? {
            return Ok(item);
        }
        Ok(proto::OutboundItem {
            delivery: proto::OutboundDelivery::Quiet as i32,
            ..item
        })
    }

    /// Encrypts what is queued for the contact at `index`, in order, now that
    /// their chat exists. The first payload shared with other devices stops it:
    /// those go out as the device takes them.
    pub(super) fn flush_queued(
        &self,
        storage: &TransactionalOpenMlsStorage,
        candidate: &mut proto::ClientCheckpoint,
        index: usize,
    ) -> Result<Vec<proto::OutboundItem>, Error> {
        let queue = &mut candidate.pairwise_contacts[index].queued;
        let own = queue
            .iter()
            .take_while(|queued| queued.waiting_id.is_empty())
            .count();
        let queued: Vec<_> = queue.drain(..own).collect();
        let contact = &candidate.pairwise_contacts[index];
        let to_own_device = self.is_own_device(candidate, &contact.member_id)?;
        queued
            .into_iter()
            .map(|queued| {
                let payload = proto::PairwisePayload::decode(queued.payload.as_slice())
                    .map_err(|_| Error::Serialization)?;
                self.encrypted_item(
                    storage,
                    contact,
                    &queued.item_id,
                    &queued.payload,
                    payload_delivery(&payload, to_own_device),
                )
            })
            .collect()
    }

    fn encrypted_item(
        &self,
        storage: &TransactionalOpenMlsStorage,
        contact: &proto::StoredPairwiseContact,
        item_id: &str,
        plaintext: &[u8],
        delivery: proto::OutboundDelivery,
    ) -> Result<proto::OutboundItem, Error> {
        let chat = group_id(&contact.group_id)?;
        let ciphertext = pairwise::encrypt(&self.identity, storage, chat, plaintext)?;
        let body = if contact.peer_accepts_sealed {
            let key = if contact.seal_key.is_empty() {
                pairwise::seal_key(storage, chat)?
            } else {
                zeroize::Zeroizing::new(contact.seal_key.clone())
            };
            proto::pairwise_envelope::Body::Sealed(pairwise::seal(
                &key,
                &contact.mailbox_address,
                &ciphertext,
            )?)
        } else {
            proto::pairwise_envelope::Body::Message(ciphertext)
        };
        Ok(proto::OutboundItem {
            delivery: delivery as i32,
            ..envelope_item(item_id.to_owned(), contact, body)
        })
    }
}

fn key_package_item(
    item_id: String,
    contact: &proto::StoredPairwiseContact,
    key_package: Vec<u8>,
) -> proto::OutboundItem {
    let relay_urls = if !contact.own_relay_urls.is_empty() {
        contact.own_relay_urls.clone()
    } else if is_relay_url(&contact.relay_url) {
        vec![contact.relay_url.clone()]
    } else {
        Vec::new()
    };
    super::envelope_item(
        item_id,
        contact,
        proto::pairwise_envelope::Body::KeyPackage(proto::PairwiseKeyPackage {
            key_package,
            relay_urls,
        }),
    )
}

/// Drops the KeyPackages and Welcomes still pending for the contact at `index`,
/// unless its mailbox is only a claim on another contact's. Each new one
/// makes the last one useless: its chat or its private keys are gone, or it is
/// the same KeyPackage. So a peer that keeps asking for a chat holds one
/// pending item, however long its relay is unreachable.
pub(super) fn drop_superseded_openings(candidate: &mut proto::ClientCheckpoint, index: usize) {
    let contact = &candidate.pairwise_contacts[index];
    if claims_anothers_mailbox(&candidate.pairwise_contacts, contact) {
        return;
    }
    candidate
        .pending_outbound
        .retain(|item| !is_opening(item, &contact.mailbox_address));
}

/// Whether a KeyPackage or Welcome is still pending for `mailbox`.
pub(super) fn holds_opening(pending_outbound: &[proto::OutboundItem], mailbox: &[u8]) -> bool {
    pending_outbound
        .iter()
        .any(|item| is_opening(item, mailbox))
}

fn is_opening(item: &proto::OutboundItem, mailbox: &[u8]) -> bool {
    item.kind == proto::OutboundKind::Pairwise as i32
        && item.destination == mailbox
        && proto::PairwiseEnvelope::decode(item.payload.as_slice()).is_ok_and(|envelope| {
            matches!(
                envelope.body,
                Some(
                    proto::pairwise_envelope::Body::KeyPackage(_)
                        | proto::pairwise_envelope::Body::Welcome(_)
                )
            )
        })
}

enum Wrapped {
    Unchanged(proto::OutboundItem),
    Into(Vec<proto::OutboundItem>),
}

fn contact_by_identity(
    candidate: &proto::ClientCheckpoint,
    identity: SigningPublicKey,
) -> Option<usize> {
    candidate
        .pairwise_contacts
        .iter()
        .position(|contact| contact.identity.as_slice() == identity.as_slice())
}

/// Whether `identity` has a 1:1 chat that can carry a group control to it.
pub(in crate::client::transaction) fn is_contact(
    candidate: &proto::ClientCheckpoint,
    identity: SigningPublicKey,
) -> bool {
    contact_by_identity(candidate, identity).is_some()
}

/// Forgets the member addition a dropped join request was asking for, so
/// the group can add someone else.
fn drop_undeliverable(candidate: &mut proto::ClientCheckpoint, item: &proto::OutboundItem) {
    candidate
        .pending_group_additions
        .retain(|addition| addition.request_id != item.item_id);
}

/// Whether the contact at `index` already has as many undelivered items as
/// automatic receipts may add to. Past it a receipt is dropped, so a contact
/// whose relay never answers cannot fill, with receipts for what they send,
/// the queue every other chat shares.
pub(super) fn holds_pending_share(candidate: &proto::ClientCheckpoint, index: usize) -> bool {
    pending_for(candidate, index).count() >= MAX_PENDING_BEFORE_RECEIPTS_DROP
}

/// Whether the contact at `index` has so much undelivered that one more message
/// would come out of what other chats need. The user's message is refused, not
/// dropped, and can be sent once some are delivered.
fn holds_pending_limit(candidate: &proto::ClientCheckpoint, index: usize) -> bool {
    pending_for(candidate, index).count() >= MAX_PENDING_PER_CONTACT
        || pending_for(candidate, index)
            .map(Message::encoded_len)
            .sum::<usize>()
            >= MAX_PENDING_BYTES_PER_CONTACT
}

pub(in crate::client::transaction) fn pending_for(
    candidate: &proto::ClientCheckpoint,
    index: usize,
) -> impl Iterator<Item = &proto::OutboundItem> {
    let mailbox = &candidate.pairwise_contacts[index].mailbox_address;
    candidate.pending_outbound.iter().filter(move |item| {
        item.kind == proto::OutboundKind::Pairwise as i32 && &item.destination == mailbox
    })
}

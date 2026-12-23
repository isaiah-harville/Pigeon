use super::outbound::holds_opening;
use super::{chat_of, contact_position, local_member, pairwise_relationship, with_mls};
use crate::client::transaction::PigeonClient;
use crate::client::transaction::group_policy::cancel_invitations;
use crate::identity::{ContactCard, MemberId, is_relay_url};
use crate::storage::{MlsScope, StateStore};
use crate::wire::{MAX_BLOCKED_PAIRWISE_MEMBERS, MAX_PENDING_OUTBOUND_ENTRIES, proto};
use crate::{Error, SecureIdentity, pairwise};

impl<S: StateStore, I: SecureIdentity> PigeonClient<S, I> {
    /// Adds a contact from their card, or refreshes how to reach one. A
    /// contact without a chat is sent a KeyPackage unless one is still pending:
    /// an outstanding one the relay took may have been lost, so it goes again.
    /// Adding a blocked member's card is deliberate, so it unblocks them.
    /// Adding someone as a contact who already asked for a chat, and whose
    /// request the user never saw, makes them one: there is nothing to accept.
    pub(in crate::client::transaction) fn stage_register_pairwise_contact(
        &self,
        register: &proto::RegisterPairwiseContact,
        candidate: &mut proto::ClientCheckpoint,
    ) -> Result<Vec<proto::OutboundItem>, Error> {
        let card = ContactCard::decode(&register.contact_card)?;
        if card.member_id() == local_member(&self.identity)? {
            return Err(Error::InvalidKey);
        }
        unblock(candidate, card.member_id());
        let relay_url = if register.relay_url.is_empty() {
            card.relay_urls().first().cloned().unwrap_or_default()
        } else if is_relay_url(&register.relay_url) {
            register.relay_url.clone()
        } else {
            return Err(Error::MalformedBundle);
        };
        let index = match contact_position(candidate, &card.member_id()) {
            Some(index) => {
                let contact = &mut candidate.pairwise_contacts[index];
                if register.relationship == proto::PairwiseRelationship::Contact as i32
                    && contact.relationship == proto::PairwiseRelationship::IncomingRequest as i32
                    && !contact.introduction_received
                {
                    contact.relationship = register.relationship;
                }
                contact.relay_url = relay_url;
                contact.own_relay_urls = register.own_relay_urls.clone();
                if contact.identity.is_empty() {
                    contact.mailbox_address = card.mailbox_address().to_vec();
                }
                index
            }
            None => {
                let key_package_floor = take_retired_floor(candidate, card.member_id());
                candidate
                    .pairwise_contacts
                    .push(proto::StoredPairwiseContact {
                        member_id: card.member_id().as_bytes().to_vec(),
                        mailbox_address: card.mailbox_address().to_vec(),
                        relay_url,
                        own_relay_urls: register.own_relay_urls.clone(),
                        relationship: register.relationship,
                        key_package_floor,
                        ..Default::default()
                    });
                candidate.pairwise_contacts.len() - 1
            }
        };
        self.stage_ask_for_chat(index, candidate)
    }

    /// Sends the contact at `index` a KeyPackage, the outstanding one if there
    /// is one, unless the chat is open or one is still on its way.
    pub(in crate::client::transaction) fn stage_ask_for_chat(
        &self,
        index: usize,
        candidate: &mut proto::ClientCheckpoint,
    ) -> Result<Vec<proto::OutboundItem>, Error> {
        let contact = &candidate.pairwise_contacts[index];
        if !contact.group_id.is_empty()
            || holds_opening(&candidate.pending_outbound, &contact.mailbox_address)
        {
            return Ok(Vec::new());
        }
        let scope = MlsScope::groups([]).and_key_packages();
        with_mls(candidate, scope, |storage, candidate| {
            if !candidate.pairwise_contacts[index]
                .pending_key_package_ref
                .is_empty()
            {
                let attempt = candidate.generation.to_be_bytes();
                return Ok(vec![
                    self.stage_key_package_again(storage, candidate, index, &attempt)?,
                ]);
            }
            Ok(vec![self.stage_key_package(storage, candidate, index)?])
        })
    }

    pub(in crate::client::transaction) fn stage_set_pairwise_relationship(
        &self,
        set: &proto::SetPairwiseRelationship,
        candidate: &mut proto::ClientCheckpoint,
    ) -> Result<(), Error> {
        let member = MemberId::from_bytes(&set.member_id)?;
        let index = contact_position(candidate, &member).ok_or(Error::InvalidKey)?;
        let contact = &mut candidate.pairwise_contacts[index];
        let current = pairwise_relationship(contact)?;
        let next = proto::PairwiseRelationship::try_from(set.relationship)
            .map_err(|_| Error::MalformedBundle)?;
        let permitted = current == next
            || matches!(
                (current, next),
                (
                    proto::PairwiseRelationship::IncomingRequest,
                    proto::PairwiseRelationship::Contact
                ) | (
                    proto::PairwiseRelationship::Contact,
                    proto::PairwiseRelationship::OutgoingRequest
                )
            );
        if !permitted {
            return Err(Error::InvalidSignature);
        }
        contact.relationship = next as i32;
        contact.introduction_received = false;
        contact.introduction_sent = false;
        Ok(())
    }

    /// Forgets a contact, their chat, and its keys. Their KeyPackage floor is
    /// kept, so a replayed KeyPackage cannot reopen the chat. Blocking also
    /// remembers the member, so no later KeyPackage of theirs opens one.
    pub(in crate::client::transaction) fn stage_remove_pairwise_contact(
        &self,
        remove: &proto::RemovePairwiseContact,
        candidate: &mut proto::ClientCheckpoint,
    ) -> Result<(), Error> {
        let member = MemberId::from_bytes(&remove.member_id)?;
        if remove.block && !is_blocked(candidate, member) {
            if candidate.blocked_pairwise_members.len() >= MAX_BLOCKED_PAIRWISE_MEMBERS {
                return Err(Error::ResourceLimit("blocked contacts"));
            }
            candidate
                .blocked_pairwise_members
                .push(member.as_bytes().to_vec());
        }
        let Some(index) = contact_position(candidate, &member) else {
            return if remove.block {
                Ok(())
            } else {
                Err(Error::InvalidKey)
            };
        };
        retire_contact(candidate, index)
    }
}

impl<S: StateStore, I: SecureIdentity> PigeonClient<S, I> {
    pub(in crate::client::transaction) fn stage_unblock_pairwise_contact(
        &self,
        unblock_command: &proto::UnblockPairwiseContact,
        candidate: &mut proto::ClientCheckpoint,
    ) -> Result<(), Error> {
        unblock(candidate, MemberId::from_bytes(&unblock_command.member_id)?);
        Ok(())
    }
}

pub(in crate::client::transaction) fn is_blocked(
    candidate: &proto::ClientCheckpoint,
    member: MemberId,
) -> bool {
    candidate
        .blocked_pairwise_members
        .iter()
        .any(|blocked| blocked.as_slice() == member.as_bytes())
}

fn unblock(candidate: &mut proto::ClientCheckpoint, member: MemberId) {
    candidate
        .blocked_pairwise_members
        .retain(|blocked| blocked.as_slice() != member.as_bytes());
}

/// Forgets the contact at `index` for good, and keeps their KeyPackage floor.
pub(in crate::client::transaction) fn retire_contact(
    candidate: &mut proto::ClientCheckpoint,
    index: usize,
) -> Result<(), Error> {
    let identity = candidate.pairwise_contacts[index].identity.clone();
    if !identity.is_empty() {
        cancel_invitations(candidate, None, &identity);
    }
    let retired = forget_contact(candidate, index)?;
    if candidate.retired_pairwise_peers.len() >= MAX_PENDING_OUTBOUND_ENTRIES {
        candidate.retired_pairwise_peers.remove(0);
    }
    candidate.retired_pairwise_peers.push(retired);
    Ok(())
}

/// Whether `contact`'s mailbox is only what its card says, and another contact
/// has the same one. Nothing pending there may be taken for `contact`'s.
pub(super) fn claims_anothers_mailbox(
    contacts: &[proto::StoredPairwiseContact],
    contact: &proto::StoredPairwiseContact,
) -> bool {
    contact.identity.is_empty()
        && contacts.iter().any(|other| {
            other.member_id != contact.member_id && other.mailbox_address == contact.mailbox_address
        })
}

/// Deletes the contact at `index` with their chat, its keys, and everything
/// pending for them, and returns the KeyPackage floor to remember them by.
pub(super) fn forget_contact(
    candidate: &mut proto::ClientCheckpoint,
    index: usize,
) -> Result<proto::RetiredPairwisePeer, Error> {
    let contact = candidate.pairwise_contacts.remove(index);
    let scope = chat_of(&contact).and_key_packages();
    with_mls(candidate, scope, |storage, _| {
        if !contact.group_id.is_empty() {
            pairwise::delete(storage, group_id(&contact.group_id)?)?;
        }
        if !contact.pending_key_package_ref.is_empty() {
            pairwise::delete_key_package(storage, &contact.pending_key_package_ref)?;
        }
        Ok(())
    })?;
    let is_theirs = !claims_anothers_mailbox(&candidate.pairwise_contacts, &contact);
    candidate.pending_outbound.retain(|item| {
        !(is_theirs
            && item.kind == proto::OutboundKind::Pairwise as i32
            && item.destination == contact.mailbox_address
            || !contact.identity.is_empty() && item.destination == contact.identity)
    });
    Ok(proto::RetiredPairwisePeer {
        member_id: contact.member_id,
        key_package_floor: contact.key_package_floor,
    })
}

/// Remembers a request evicted to make room. It goes where the next entry to
/// forget is taken from, and nowhere once the list is full, so strangers never
/// push out the floor of a contact the user removed.
pub(super) fn retire_evicted_peer(
    candidate: &mut proto::ClientCheckpoint,
    peer: proto::RetiredPairwisePeer,
) {
    if candidate.retired_pairwise_peers.len() < MAX_PENDING_OUTBOUND_ENTRIES {
        candidate.retired_pairwise_peers.insert(0, peer);
    }
}

/// The floor a removed contact left behind, moved back onto the contact.
pub(in crate::client::transaction) fn take_retired_floor(
    candidate: &mut proto::ClientCheckpoint,
    member: MemberId,
) -> u64 {
    match candidate
        .retired_pairwise_peers
        .iter()
        .position(|retired| retired.member_id.as_slice() == member.as_bytes())
    {
        Some(index) => {
            candidate
                .retired_pairwise_peers
                .remove(index)
                .key_package_floor
        }
        None => 0,
    }
}

pub(super) fn group_id(bytes: &[u8]) -> Result<crate::GroupId, Error> {
    Ok(crate::GroupId::from_bytes(
        bytes.try_into().map_err(|_| Error::Serialization)?,
    ))
}

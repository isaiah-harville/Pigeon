use prost::Message;

use super::{
    GroupInviteInbox, GroupInviteIntent, GroupInviteMaterial, GroupInviteMode, GroupInviteTicket,
    MAX_CIPHERTEXT_BYTES, MAX_CONSUMED_REQUESTS, MAX_INBOX_STATE_BYTES,
};
use crate::Error;
use crate::group::GroupId;
use crate::identity::group::hpke::{KemInbox, seal};
use crate::identity::group::material::GroupJoinMaterial;
use crate::identity::group::reply::{GroupInviteReplyStatus, seal_reply};
use crate::identity::group::request::GroupJoinRequest;
use crate::identity::group::welcome::seal_welcome;
use crate::identity::{Signature, SigningKeypair, SigningPublicKey};
use crate::wire::{check_version, decode_bounded, fixed, proto};

const INBOX_STATE_VERSION: u32 = 2;
const REQUEST_INFO: &[u8] = b"pigeon.group-invite.request.v2";
const MATERIAL_INFO: &[u8] = b"pigeon.group-invite.material.v2";

impl GroupInviteMaterial {
    pub fn request_id(&self) -> [u8; 32] {
        self.request_id
    }
    pub fn material(&self) -> &GroupJoinMaterial {
        &self.material
    }
}

impl GroupInviteInbox {
    pub fn create(
        group_id: GroupId,
        coordination_id: [u8; 32],
        coordinator_public_key: SigningPublicKey,
        relay_url: String,
        mode: GroupInviteMode,
        expires_at_ms: i64,
    ) -> Result<(GroupInviteTicket, Self), Error> {
        let kem = KemInbox::generate()?;
        let mailbox_signing_key = SigningKeypair::generate()?;
        let inbox_address = mailbox_signing_key.public_key();
        let ticket = GroupInviteTicket::new(
            group_id,
            coordination_id,
            coordinator_public_key,
            relay_url,
            inbox_address,
            kem.public_key().to_vec(),
            mode,
            expires_at_ms,
        )?;
        let inbox = Self {
            kem,
            mailbox_signing_key,
            ticket_digest: ticket.digest(),
            consumed_request_ids: Vec::new(),
        };
        Ok((ticket, inbox))
    }

    pub fn seal_request(
        ticket: &GroupInviteTicket,
        intent: &GroupInviteIntent,
        now_ms: i64,
    ) -> Result<Vec<u8>, Error> {
        ticket.validate(now_ms)?;
        intent.verify(ticket)?;
        seal(
            ticket.inbox_kem_public_key(),
            REQUEST_INFO,
            &ticket.digest(),
            &intent.encode(),
            MAX_CIPHERTEXT_BYTES,
        )
    }

    pub fn open_request(
        &mut self,
        ticket: &GroupInviteTicket,
        ciphertext: &[u8],
        now_ms: i64,
    ) -> Result<GroupInviteIntent, Error> {
        ticket.validate(now_ms)?;
        if ticket.digest() != self.ticket_digest {
            return Err(Error::InvalidSignature);
        }
        let plaintext = self.kem.open(
            REQUEST_INFO,
            &self.ticket_digest,
            ciphertext,
            MAX_CIPHERTEXT_BYTES,
        )?;
        let intent = GroupInviteIntent::decode(&plaintext)?;
        intent.verify(ticket)?;
        if self.consumed_request_ids.contains(&intent.request_id()) {
            return Err(Error::InvalidSignature);
        }
        if self.consumed_request_ids.len() >= MAX_CONSUMED_REQUESTS {
            return Err(Error::ResourceLimit("group invite requests"));
        }
        self.consumed_request_ids.push(intent.request_id());
        Ok(intent)
    }

    pub fn seal_material(
        ticket: &GroupInviteTicket,
        request_id: [u8; 32],
        material: &GroupJoinMaterial,
        now_ms: i64,
    ) -> Result<Vec<u8>, Error> {
        ticket.validate(now_ms)?;
        if request_id == [0; 32] || material.member_keys().group_id() != ticket.group_id() {
            return Err(Error::InvalidSignature);
        }
        let plaintext = proto::GroupInviteMaterial {
            version: 1,
            ticket_digest: ticket.digest().to_vec(),
            request_id: request_id.to_vec(),
            material: material.encode(),
        }
        .encode_to_vec();
        seal(
            ticket.inbox_kem_public_key(),
            MATERIAL_INFO,
            &ticket.digest(),
            &plaintext,
            MAX_CIPHERTEXT_BYTES,
        )
    }

    pub fn open_material(
        &mut self,
        ticket: &GroupInviteTicket,
        ciphertext: &[u8],
        now_ms: i64,
    ) -> Result<GroupInviteMaterial, Error> {
        ticket.validate(now_ms)?;
        if ticket.digest() != self.ticket_digest {
            return Err(Error::InvalidSignature);
        }
        let plaintext = self.kem.open(
            MATERIAL_INFO,
            &self.ticket_digest,
            ciphertext,
            MAX_CIPHERTEXT_BYTES,
        )?;
        let wire = proto::GroupInviteMaterial::decode(plaintext.as_slice())
            .map_err(|_| Error::MalformedBundle)?;
        if wire.encode_to_vec() != plaintext
            || wire.version != 1
            || fixed(&wire.ticket_digest, Error::MalformedBundle)? != self.ticket_digest
        {
            return Err(Error::InvalidSignature);
        }
        let request_id = fixed(&wire.request_id, Error::MalformedBundle)?;
        let material = GroupJoinMaterial::decode(&wire.material)?;
        if request_id == [0; 32] || material.member_keys().group_id() != ticket.group_id() {
            return Err(Error::InvalidSignature);
        }
        Ok(GroupInviteMaterial {
            request_id,
            material,
        })
    }

    pub fn export_state(&self) -> Result<Vec<u8>, Error> {
        let encoded = proto::GroupInviteInboxState {
            version: INBOX_STATE_VERSION,
            ticket_digest: self.ticket_digest.to_vec(),
            kem_seed: self.kem.seed().to_vec(),
            consumed_request_ids: self
                .consumed_request_ids
                .iter()
                .map(|id| id.to_vec())
                .collect(),
            mailbox_signing_seed: self.mailbox_signing_key.seed().to_vec(),
        }
        .encode_to_vec();
        if encoded.len() > MAX_INBOX_STATE_BYTES {
            return Err(Error::ResourceLimit("group invite inbox state bytes"));
        }
        Ok(encoded)
    }

    pub fn import_state(state: &[u8], ticket: &GroupInviteTicket) -> Result<Self, Error> {
        let decoded: proto::GroupInviteInboxState = decode_bounded(
            state,
            MAX_INBOX_STATE_BYTES,
            Error::ResourceLimit("group invite inbox state bytes"),
            Error::Serialization,
        )?;
        check_version(
            "group invite inbox state",
            decoded.version,
            INBOX_STATE_VERSION,
        )?;
        let ticket_digest = fixed(&decoded.ticket_digest, Error::MalformedBundle)?;
        if ticket_digest != ticket.digest()
            || decoded.consumed_request_ids.len() > MAX_CONSUMED_REQUESTS
        {
            return Err(Error::InvalidSignature);
        }
        let mut consumed_request_ids = Vec::with_capacity(decoded.consumed_request_ids.len());
        for id in decoded.consumed_request_ids {
            let id = fixed(&id, Error::MalformedBundle)?;
            if id == [0; 32] || consumed_request_ids.contains(&id) {
                return Err(Error::MalformedBundle);
            }
            consumed_request_ids.push(id);
        }
        let kem = KemInbox::decode_seed(&decoded.kem_seed)?;
        if kem.public_key() != ticket.inbox_kem_public_key() {
            return Err(Error::InvalidSignature);
        }
        let mailbox_signing_key = SigningKeypair::from_seed(&zeroize::Zeroizing::new(fixed(
            &decoded.mailbox_signing_seed,
            Error::MalformedBundle,
        )?));
        if mailbox_signing_key.public_key() != ticket.inbox_address {
            return Err(Error::InvalidSignature);
        }
        Ok(Self {
            kem,
            mailbox_signing_key,
            ticket_digest,
            consumed_request_ids,
        })
    }

    /// Answers the pairwise relay's subscription challenge for this invite
    /// mailbox. The private key remains in the sealed inbox state.
    pub fn sign_mailbox_challenge(&self, nonce: &[u8]) -> Result<Signature, Error> {
        let nonce = nonce.try_into().map_err(|_| Error::MalformedBundle)?;
        Ok(self.mailbox_signing_key.sign_mailbox_challenge(nonce))
    }

    pub fn seal_reply(
        &self,
        ticket: &GroupInviteTicket,
        intent: &GroupInviteIntent,
        status: GroupInviteReplyStatus,
        join_request: Option<&GroupJoinRequest>,
        now_ms: i64,
    ) -> Result<Vec<u8>, Error> {
        ticket.validate(now_ms)?;
        if ticket.digest() != self.ticket_digest {
            return Err(Error::InvalidSignature);
        }
        seal_reply(
            &self.mailbox_signing_key,
            ticket,
            intent,
            status,
            join_request,
        )
    }

    /// Seals an encoded Welcome locator for the joiner `intent` names.
    pub fn seal_welcome(
        &self,
        ticket: &GroupInviteTicket,
        intent: &GroupInviteIntent,
        welcome_locator: &[u8],
    ) -> Result<Vec<u8>, Error> {
        if ticket.digest() != self.ticket_digest {
            return Err(Error::InvalidSignature);
        }
        seal_welcome(&self.mailbox_signing_key, ticket, intent, welcome_locator)
    }
}

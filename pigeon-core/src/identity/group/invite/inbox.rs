use ed25519_dalek::{Signer, SigningKey};
use prost::Message;
use vodozemac::olm::{Account as OlmAccount, AccountPickle, OlmMessage};

use super::{
    GroupInviteInbox, GroupInviteIntent, GroupInviteMaterial, GroupInviteMode, GroupInviteTicket,
    MAX_CIPHERTEXT_BYTES, MAX_CONSUMED_REQUESTS, MAX_INBOX_STATE_BYTES,
};
use crate::Error;
use crate::group::GroupId;
use crate::identity::group::material::GroupJoinMaterial;
use crate::identity::group::reply::{GroupInviteReplyStatus, seal_reply};
use crate::identity::group::request::GroupJoinRequest;
use crate::identity::{decode_olm_message, encode_olm_message};
use crate::wire::{check_version, decode_bounded, fixed, proto};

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
        coordinator_public_key: [u8; 32],
        relay_url: String,
        mode: GroupInviteMode,
        expires_at_ms: i64,
    ) -> Result<(GroupInviteTicket, Self), Error> {
        let mut olm = OlmAccount::new();
        olm.generate_fallback_key();
        let fallback = olm
            .fallback_key()
            .into_values()
            .next()
            .ok_or(Error::InvalidKey)?
            .to_bytes();
        let mut signing_seed = [0; 32];
        getrandom::getrandom(&mut signing_seed).map_err(|_| Error::Entropy)?;
        let mailbox_signing_key = SigningKey::from_bytes(&signing_seed);
        let inbox_address = mailbox_signing_key.verifying_key().to_bytes();
        let ticket = GroupInviteTicket::new(
            group_id,
            coordination_id,
            coordinator_public_key,
            relay_url,
            inbox_address,
            olm.curve25519_key().to_bytes(),
            fallback,
            mode,
            expires_at_ms,
        )?;
        let inbox = Self {
            olm,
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
        let sender = OlmAccount::new();
        let recipient = vodozemac::Curve25519PublicKey::from_bytes(ticket.inbox_curve_identity_key);
        let prekey = vodozemac::Curve25519PublicKey::from_bytes(ticket.inbox_fallback_prekey);
        let mut session = sender.create_outbound_session(
            vodozemac::olm::SessionConfig::default(),
            recipient,
            prekey,
        )?;
        let message = session.encrypt(intent.encode())?;
        let ciphertext = proto::GroupInviteCiphertext {
            version: 1,
            sender_curve_identity_key: sender.curve25519_key().to_bytes().to_vec(),
            olm_message: encode_olm_message(&message),
        }
        .encode_to_vec();
        if ciphertext.len() > MAX_CIPHERTEXT_BYTES {
            return Err(Error::ResourceLimit("group invite ciphertext bytes"));
        }
        Ok(ciphertext)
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
        let (candidate, plaintext) = self.decrypt_content(ciphertext)?;
        let intent = GroupInviteIntent::decode(&plaintext)?;
        intent.verify(ticket)?;
        if self.consumed_request_ids.contains(&intent.request_id()) {
            return Err(Error::InvalidSignature);
        }
        if self.consumed_request_ids.len() >= MAX_CONSUMED_REQUESTS {
            return Err(Error::ResourceLimit("group invite requests"));
        }
        self.olm = candidate;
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
        Self::seal_plaintext(ticket, &plaintext)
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
        let (candidate, plaintext) = self.decrypt_content(ciphertext)?;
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
        self.olm = candidate;
        Ok(GroupInviteMaterial {
            request_id,
            material,
        })
    }

    fn decrypt_content(&self, ciphertext: &[u8]) -> Result<(OlmAccount, Vec<u8>), Error> {
        let encoded: proto::GroupInviteCiphertext = decode_bounded(
            ciphertext,
            MAX_CIPHERTEXT_BYTES,
            Error::ResourceLimit("group invite ciphertext bytes"),
            Error::MalformedBundle,
        )?;
        if encoded.version != 1 || encoded.encode_to_vec() != ciphertext {
            return Err(Error::MalformedBundle);
        }
        let sender = vodozemac::Curve25519PublicKey::from_bytes(fixed(
            &encoded.sender_curve_identity_key,
            Error::MalformedBundle,
        )?);
        let message = decode_olm_message(&encoded.olm_message)?;
        let OlmMessage::PreKey(prekey_message) = message else {
            return Err(Error::NotAPreKeyMessage);
        };
        let mut candidate = OlmAccount::from_pickle(self.olm.pickle());
        let inbound = candidate.create_inbound_session(
            vodozemac::olm::SessionConfig::default(),
            sender,
            &prekey_message,
        )?;
        Ok((candidate, inbound.plaintext))
    }

    fn seal_plaintext(ticket: &GroupInviteTicket, plaintext: &[u8]) -> Result<Vec<u8>, Error> {
        let sender = OlmAccount::new();
        let recipient = vodozemac::Curve25519PublicKey::from_bytes(ticket.inbox_curve_identity_key);
        let prekey = vodozemac::Curve25519PublicKey::from_bytes(ticket.inbox_fallback_prekey);
        let mut session = sender.create_outbound_session(
            vodozemac::olm::SessionConfig::default(),
            recipient,
            prekey,
        )?;
        let message = session.encrypt(plaintext)?;
        let ciphertext = proto::GroupInviteCiphertext {
            version: 1,
            sender_curve_identity_key: sender.curve25519_key().to_bytes().to_vec(),
            olm_message: encode_olm_message(&message),
        }
        .encode_to_vec();
        if ciphertext.len() > MAX_CIPHERTEXT_BYTES {
            return Err(Error::ResourceLimit("group invite ciphertext bytes"));
        }
        Ok(ciphertext)
    }

    pub fn export_state(&self) -> Result<Vec<u8>, Error> {
        let pickle = serde_json::to_vec(&self.olm.pickle()).map_err(|_| Error::Serialization)?;
        let encoded = proto::GroupInviteInboxState {
            version: 1,
            ticket_digest: self.ticket_digest.to_vec(),
            olm_pickle: pickle,
            consumed_request_ids: self
                .consumed_request_ids
                .iter()
                .map(|id| id.to_vec())
                .collect(),
            mailbox_signing_seed: self.mailbox_signing_key.to_bytes().to_vec(),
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
        check_version("group invite inbox state", decoded.version, 1)?;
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
        let pickle: AccountPickle =
            serde_json::from_slice(&decoded.olm_pickle).map_err(|_| Error::Serialization)?;
        let olm = OlmAccount::from_pickle(pickle);
        if olm.curve25519_key().to_bytes() != ticket.inbox_curve_identity_key {
            return Err(Error::InvalidSignature);
        }
        let mailbox_signing_key = SigningKey::from_bytes(&fixed(
            &decoded.mailbox_signing_seed,
            Error::MalformedBundle,
        )?);
        if mailbox_signing_key.verifying_key().to_bytes() != ticket.inbox_address {
            return Err(Error::InvalidSignature);
        }
        Ok(Self {
            olm,
            mailbox_signing_key,
            ticket_digest,
            consumed_request_ids,
        })
    }

    /// Signs the pairwise relay's 32-byte subscription nonce for this invite
    /// mailbox. The private key remains in the sealed inbox state.
    pub fn sign_mailbox_challenge(&self, nonce: &[u8]) -> Result<[u8; 64], Error> {
        if nonce.len() != 32 {
            return Err(Error::MalformedBundle);
        }
        Ok(self.mailbox_signing_key.sign(nonce).to_bytes())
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
}

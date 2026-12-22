use prost::Message;

use super::{
    GroupInviteIntent, GroupInviteTicket, INTENT_DOMAIN, INTENT_VERSION, MAX_INTENT_BYTES,
};
use crate::Error;
use crate::identity::group::hpke::KEM_PUBLIC_KEY_BYTES;
use crate::identity::{IdentityPurpose, SecureIdentity, Signature, SigningPublicKey};
use crate::wire::{check_version, decode_bounded, fixed, proto};

impl GroupInviteIntent {
    pub fn create(
        identity: &impl SecureIdentity,
        ticket: &GroupInviteTicket,
        request_id: [u8; 32],
        reply_address: SigningPublicKey,
        reply_kem_public_key: Vec<u8>,
    ) -> Result<Self, Error> {
        let requester_identity = identity.ensure_public_key(IdentityPurpose::Root)?;
        let ticket_digest = ticket.digest();
        let signature = identity.sign(
            IdentityPurpose::Root,
            &intent_transcript(
                ticket_digest,
                requester_identity,
                request_id,
                reply_address,
                &reply_kem_public_key,
            ),
        )?;
        let intent = Self {
            ticket_digest,
            requester_identity,
            request_id,
            reply_address,
            reply_kem_public_key,
            signature,
        };
        intent.verify(ticket)?;
        Ok(intent)
    }

    pub fn verify(&self, ticket: &GroupInviteTicket) -> Result<(), Error> {
        if self.ticket_digest != ticket.digest()
            || self.request_id == [0; 32]
            || self.reply_kem_public_key.len() != KEM_PUBLIC_KEY_BYTES
        {
            return Err(Error::InvalidSignature);
        }
        self.requester_identity.verify(
            &intent_transcript(
                self.ticket_digest,
                self.requester_identity,
                self.request_id,
                self.reply_address,
                &self.reply_kem_public_key,
            ),
            &self.signature,
        )
    }

    pub fn requester_identity(&self) -> SigningPublicKey {
        self.requester_identity
    }

    pub fn request_id(&self) -> [u8; 32] {
        self.request_id
    }

    pub fn reply_address(&self) -> SigningPublicKey {
        self.reply_address
    }

    pub fn reply_kem_public_key(&self) -> &[u8] {
        &self.reply_kem_public_key
    }

    pub fn encode(&self) -> Vec<u8> {
        proto::GroupInviteIntent {
            version: INTENT_VERSION,
            ticket_digest: self.ticket_digest.to_vec(),
            requester_identity: self.requester_identity.to_vec(),
            request_id: self.request_id.to_vec(),
            signature: self.signature.to_vec(),
            reply_address: self.reply_address.to_vec(),
            reply_kem_public_key: self.reply_kem_public_key.clone(),
        }
        .encode_to_vec()
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, Error> {
        let wire: proto::GroupInviteIntent = decode_bounded(
            bytes,
            MAX_INTENT_BYTES,
            Error::ResourceLimit("group invite intent bytes"),
            Error::MalformedBundle,
        )?;
        if wire.encode_to_vec() != bytes {
            return Err(Error::MalformedBundle);
        }
        check_version("group invite intent", wire.version, INTENT_VERSION)?;
        Ok(Self {
            ticket_digest: fixed(&wire.ticket_digest, Error::MalformedBundle)?,
            requester_identity: SigningPublicKey::from_bytes(&wire.requester_identity)
                .map_err(|_| Error::MalformedBundle)?,
            request_id: fixed(&wire.request_id, Error::MalformedBundle)?,
            reply_address: SigningPublicKey::from_bytes(&wire.reply_address)
                .map_err(|_| Error::MalformedBundle)?,
            reply_kem_public_key: wire.reply_kem_public_key,
            signature: Signature::from_bytes(&wire.signature)?,
        })
    }
}

fn intent_transcript(
    ticket_digest: [u8; 32],
    requester_identity: SigningPublicKey,
    request_id: [u8; 32],
    reply_address: SigningPublicKey,
    reply_kem_public_key: &[u8],
) -> Vec<u8> {
    let mut transcript = Vec::with_capacity(
        INTENT_DOMAIN.len()
            + 4
            + 32 * 2
            + 2 * crate::identity::SIGNING_PUBLIC_KEY_BYTES
            + reply_kem_public_key.len(),
    );
    transcript.extend_from_slice(INTENT_DOMAIN);
    transcript.extend_from_slice(&INTENT_VERSION.to_be_bytes());
    transcript.extend_from_slice(&ticket_digest);
    transcript.extend_from_slice(requester_identity.as_bytes());
    transcript.extend_from_slice(&request_id);
    transcript.extend_from_slice(reply_address.as_bytes());
    transcript.extend_from_slice(reply_kem_public_key);
    transcript
}

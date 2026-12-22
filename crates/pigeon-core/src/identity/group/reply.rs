use prost::Message;

use super::hpke::{KemInbox, seal};
use super::invite::{GroupInviteIntent, GroupInviteTicket};
use super::request::GroupJoinRequest;
use crate::Error;
use crate::identity::{Signature, SigningKeypair, SigningPublicKey};
use crate::wire::{
    MAX_GROUP_INVITE_REPLY_BYTES as MAX_REPLY_BYTES, check_version, decode_bounded, fixed, proto,
};

const REPLY_VERSION: u32 = 1;
const MAX_REPLY_STATE_BYTES: usize = 64 * 1024;
const REPLY_DOMAIN: &[u8] = b"pigeon.identity.group-invite-reply.v1";
const REPLY_INFO: &[u8] = b"pigeon.group-invite.reply.v2";
const REPLY_STATE_VERSION: u32 = 2;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GroupInviteReplyStatus {
    Approved,
    Rejected,
    Expired,
    Full,
}

impl GroupInviteReplyStatus {
    fn to_proto(self) -> proto::GroupInviteReplyStatus {
        match self {
            Self::Approved => proto::GroupInviteReplyStatus::Approved,
            Self::Rejected => proto::GroupInviteReplyStatus::Rejected,
            Self::Expired => proto::GroupInviteReplyStatus::Expired,
            Self::Full => proto::GroupInviteReplyStatus::Full,
        }
    }

    fn from_proto(value: i32) -> Result<Self, Error> {
        match proto::GroupInviteReplyStatus::try_from(value) {
            Ok(proto::GroupInviteReplyStatus::Approved) => Ok(Self::Approved),
            Ok(proto::GroupInviteReplyStatus::Rejected) => Ok(Self::Rejected),
            Ok(proto::GroupInviteReplyStatus::Expired) => Ok(Self::Expired),
            Ok(proto::GroupInviteReplyStatus::Full) => Ok(Self::Full),
            _ => Err(Error::MalformedBundle),
        }
    }
}

#[derive(Clone, Debug)]
pub struct GroupInviteReply {
    ticket_digest: [u8; 32],
    request_id: [u8; 32],
    status: GroupInviteReplyStatus,
    join_request: Option<GroupJoinRequest>,
    signature: Signature,
}

impl GroupInviteReply {
    pub(super) fn create(
        signer: &SigningKeypair,
        ticket: &GroupInviteTicket,
        intent: &GroupInviteIntent,
        status: GroupInviteReplyStatus,
        join_request: Option<&GroupJoinRequest>,
    ) -> Result<Self, Error> {
        intent.verify(ticket)?;
        check_join_request(status, join_request, ticket)?;
        let ticket_digest = ticket.digest();
        let request_id = intent.request_id();
        let join_request = join_request.cloned();
        let signature = signer.sign(&transcript(
            ticket_digest,
            request_id,
            status,
            join_request.as_ref(),
        ));
        Ok(Self {
            ticket_digest,
            request_id,
            status,
            join_request,
            signature,
        })
    }

    fn verify(
        &self,
        ticket: &GroupInviteTicket,
        expected_request_id: [u8; 32],
    ) -> Result<(), Error> {
        if self.ticket_digest != ticket.digest() || self.request_id != expected_request_id {
            return Err(Error::InvalidSignature);
        }
        check_join_request(self.status, self.join_request.as_ref(), ticket)?;
        ticket.inbox_address().verify(
            &transcript(
                self.ticket_digest,
                self.request_id,
                self.status,
                self.join_request.as_ref(),
            ),
            &self.signature,
        )
    }

    pub fn status(&self) -> GroupInviteReplyStatus {
        self.status
    }
    pub fn join_request(&self) -> Option<&GroupJoinRequest> {
        self.join_request.as_ref()
    }
    pub fn request_id(&self) -> [u8; 32] {
        self.request_id
    }

    fn encode(&self) -> Vec<u8> {
        proto::GroupInviteReply {
            version: REPLY_VERSION,
            ticket_digest: self.ticket_digest.to_vec(),
            request_id: self.request_id.to_vec(),
            status: self.status.to_proto() as i32,
            group_join_request: self
                .join_request
                .as_ref()
                .map(GroupJoinRequest::encode)
                .unwrap_or_default(),
            signature: self.signature.to_vec(),
        }
        .encode_to_vec()
    }

    fn decode(bytes: &[u8]) -> Result<Self, Error> {
        let wire: proto::GroupInviteReply = decode_bounded(
            bytes,
            MAX_REPLY_BYTES,
            Error::ResourceLimit("group invite reply bytes"),
            Error::MalformedBundle,
        )?;
        if wire.encode_to_vec() != bytes {
            return Err(Error::MalformedBundle);
        }
        check_version("group invite reply", wire.version, REPLY_VERSION)?;
        Ok(Self {
            ticket_digest: fixed(&wire.ticket_digest, Error::MalformedBundle)?,
            request_id: fixed(&wire.request_id, Error::MalformedBundle)?,
            status: GroupInviteReplyStatus::from_proto(wire.status)?,
            join_request: if wire.group_join_request.is_empty() {
                None
            } else {
                Some(GroupJoinRequest::decode(&wire.group_join_request)?)
            },
            signature: Signature::from_bytes(&wire.signature)?,
        })
    }
}

fn transcript(
    ticket_digest: [u8; 32],
    request_id: [u8; 32],
    status: GroupInviteReplyStatus,
    join_request: Option<&GroupJoinRequest>,
) -> Vec<u8> {
    let request = join_request
        .map(GroupJoinRequest::encode)
        .unwrap_or_default();
    let mut bytes = Vec::with_capacity(REPLY_DOMAIN.len() + 4 + 32 * 2 + 8 + request.len());
    bytes.extend_from_slice(REPLY_DOMAIN);
    bytes.extend_from_slice(&REPLY_VERSION.to_be_bytes());
    bytes.extend_from_slice(&ticket_digest);
    bytes.extend_from_slice(&request_id);
    bytes.extend_from_slice(&(status.to_proto() as u32).to_be_bytes());
    bytes.extend_from_slice(&(request.len() as u32).to_be_bytes());
    bytes.extend_from_slice(&request);
    bytes
}

pub struct GroupInviteReplyInbox {
    kem: KemInbox,
    mailbox_signing_key: SigningKeypair,
    ticket_digest: [u8; 32],
    request_id: [u8; 32],
    consumed: bool,
}

impl GroupInviteReplyInbox {
    pub fn create(ticket: &GroupInviteTicket, request_id: [u8; 32]) -> Result<Self, Error> {
        if request_id == [0; 32] {
            return Err(Error::MalformedBundle);
        }
        Ok(Self {
            kem: KemInbox::generate()?,
            mailbox_signing_key: SigningKeypair::generate()?,
            ticket_digest: ticket.digest(),
            request_id,
            consumed: false,
        })
    }

    pub fn address(&self) -> SigningPublicKey {
        self.mailbox_signing_key.public_key()
    }
    pub fn kem_public_key(&self) -> &[u8] {
        self.kem.public_key()
    }

    pub fn sign_mailbox_challenge(&self, nonce: &[u8]) -> Result<Signature, Error> {
        let nonce = nonce.try_into().map_err(|_| Error::MalformedBundle)?;
        Ok(self.mailbox_signing_key.sign_mailbox_challenge(nonce))
    }

    pub fn open_reply(
        &mut self,
        ticket: &GroupInviteTicket,
        ciphertext: &[u8],
        _now_ms: i64,
    ) -> Result<GroupInviteReply, Error> {
        if self.consumed || self.ticket_digest != ticket.digest() {
            return Err(Error::InvalidSignature);
        }
        let plaintext = self.kem.open(
            REPLY_INFO,
            &reply_aad(self.ticket_digest, self.request_id),
            ciphertext,
            MAX_REPLY_BYTES,
        )?;
        let reply = GroupInviteReply::decode(&plaintext)?;
        reply.verify(ticket, self.request_id)?;
        self.consumed = true;
        Ok(reply)
    }

    /// Opens the Welcome locator the admin sends after approving the request,
    /// and returns it encoded. Works after the reply was opened.
    pub fn open_welcome(
        &self,
        ticket: &GroupInviteTicket,
        ciphertext: &[u8],
    ) -> Result<Vec<u8>, Error> {
        if self.ticket_digest != ticket.digest() {
            return Err(Error::InvalidSignature);
        }
        super::welcome::open_welcome(&self.kem, ticket, self.request_id, ciphertext)
    }

    pub fn export_state(&self) -> Result<Vec<u8>, Error> {
        let bytes = proto::GroupInviteReplyInboxState {
            version: REPLY_STATE_VERSION,
            ticket_digest: self.ticket_digest.to_vec(),
            request_id: self.request_id.to_vec(),
            mailbox_signing_seed: self.mailbox_signing_key.seed().to_vec(),
            consumed: self.consumed,
            kem_seed: self.kem.seed().to_vec(),
        }
        .encode_to_vec();
        if bytes.len() > MAX_REPLY_STATE_BYTES {
            return Err(Error::ResourceLimit("group invite reply inbox state bytes"));
        }
        Ok(bytes)
    }

    pub fn import_state(bytes: &[u8], ticket: &GroupInviteTicket) -> Result<Self, Error> {
        let state: proto::GroupInviteReplyInboxState = decode_bounded(
            bytes,
            MAX_REPLY_STATE_BYTES,
            Error::ResourceLimit("group invite reply inbox state bytes"),
            Error::Serialization,
        )?;
        check_version(
            "group invite reply inbox state",
            state.version,
            REPLY_STATE_VERSION,
        )?;
        let ticket_digest = fixed(&state.ticket_digest, Error::MalformedBundle)?;
        if ticket_digest != ticket.digest() {
            return Err(Error::InvalidSignature);
        }
        let request_id = fixed(&state.request_id, Error::MalformedBundle)?;
        let mailbox_signing_key = SigningKeypair::from_seed(&zeroize::Zeroizing::new(fixed(
            &state.mailbox_signing_seed,
            Error::MalformedBundle,
        )?));
        Ok(Self {
            kem: KemInbox::decode_seed(&state.kem_seed)?,
            mailbox_signing_key,
            ticket_digest,
            request_id,
            consumed: state.consumed,
        })
    }
}

pub(super) fn seal_reply(
    signer: &SigningKeypair,
    ticket: &GroupInviteTicket,
    intent: &GroupInviteIntent,
    status: GroupInviteReplyStatus,
    join_request: Option<&GroupJoinRequest>,
) -> Result<Vec<u8>, Error> {
    let reply = GroupInviteReply::create(signer, ticket, intent, status, join_request)?;
    seal(
        intent.reply_kem_public_key(),
        REPLY_INFO,
        &reply_aad(ticket.digest(), intent.request_id()),
        &reply.encode(),
        MAX_REPLY_BYTES,
    )
}

fn reply_aad(ticket_digest: [u8; 32], request_id: [u8; 32]) -> [u8; 64] {
    let mut aad = [0; 64];
    aad[..32].copy_from_slice(&ticket_digest);
    aad[32..].copy_from_slice(&request_id);
    aad
}

fn check_join_request(
    status: GroupInviteReplyStatus,
    join_request: Option<&GroupJoinRequest>,
    ticket: &GroupInviteTicket,
) -> Result<(), Error> {
    match (status, join_request) {
        (GroupInviteReplyStatus::Approved, Some(request)) => {
            request.verify()?;
            if request.group_id() != ticket.group_id()
                || request.coordination_id() != ticket.coordination_id()
                || request.relay_url() != ticket.relay_url()
            {
                return Err(Error::InvalidSignature);
            }
            Ok(())
        }
        (GroupInviteReplyStatus::Approved, None) | (_, Some(_)) => Err(Error::MalformedBundle),
        _ => Ok(()),
    }
}

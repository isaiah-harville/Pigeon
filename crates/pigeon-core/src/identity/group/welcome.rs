//! The Welcome locator an admin sends an approved invite joiner, who is not a
//! contact and so has no chat to carry it. It reaches the joiner the way the
//! invite reply does: signed by the invite mailbox key the ticket pins, then
//! sealed to the joiner's reply inbox under its own HPKE info string.

use prost::Message;

use super::hpke::{KemInbox, seal};
use super::invite::{GroupInviteIntent, GroupInviteTicket};
use crate::Error;
use crate::identity::{Signature, SigningKeypair};
use crate::wire::{MAX_GROUP_INVITE_REPLY_BYTES, check_version, decode_bounded, fixed, proto};

const WELCOME_VERSION: u32 = 1;
const WELCOME_DOMAIN: &[u8] = b"pigeon.identity.group-invite-welcome.v1";
const WELCOME_INFO: &[u8] = b"pigeon.group-invite.welcome.v1";
const MAX_LOCATOR_BYTES: usize = 4 * 1024;

pub(super) fn seal_welcome(
    signer: &SigningKeypair,
    ticket: &GroupInviteTicket,
    intent: &GroupInviteIntent,
    welcome_locator: &[u8],
) -> Result<Vec<u8>, Error> {
    intent.verify(ticket)?;
    if welcome_locator.is_empty() || welcome_locator.len() > MAX_LOCATOR_BYTES {
        return Err(Error::MalformedBundle);
    }
    let ticket_digest = ticket.digest();
    let request_id = intent.request_id();
    let signature = signer.sign(&transcript(ticket_digest, request_id, welcome_locator));
    let plaintext = proto::GroupInviteWelcome {
        version: WELCOME_VERSION,
        ticket_digest: ticket_digest.to_vec(),
        request_id: request_id.to_vec(),
        welcome_locator: welcome_locator.to_vec(),
        signature: signature.to_vec(),
    }
    .encode_to_vec();
    seal(
        intent.reply_kem_public_key(),
        WELCOME_INFO,
        &aad(ticket_digest, request_id),
        &plaintext,
        MAX_GROUP_INVITE_REPLY_BYTES,
    )
}

/// Opens a sealed Welcome locator and returns the encoded locator once the
/// ticket's invite mailbox key verifies it.
pub(super) fn open_welcome(
    kem: &KemInbox,
    ticket: &GroupInviteTicket,
    request_id: [u8; 32],
    ciphertext: &[u8],
) -> Result<Vec<u8>, Error> {
    let ticket_digest = ticket.digest();
    let plaintext = kem.open(
        WELCOME_INFO,
        &aad(ticket_digest, request_id),
        ciphertext,
        MAX_GROUP_INVITE_REPLY_BYTES,
    )?;
    let wire: proto::GroupInviteWelcome = decode_bounded(
        &plaintext,
        MAX_GROUP_INVITE_REPLY_BYTES,
        Error::ResourceLimit("group invite welcome bytes"),
        Error::MalformedBundle,
    )?;
    if wire.encode_to_vec() != plaintext {
        return Err(Error::MalformedBundle);
    }
    check_version("group invite welcome", wire.version, WELCOME_VERSION)?;
    if fixed::<32, _>(&wire.ticket_digest, Error::MalformedBundle)? != ticket_digest
        || fixed::<32, _>(&wire.request_id, Error::MalformedBundle)? != request_id
        || wire.welcome_locator.is_empty()
        || wire.welcome_locator.len() > MAX_LOCATOR_BYTES
    {
        return Err(Error::InvalidSignature);
    }
    ticket.inbox_address().verify(
        &transcript(ticket_digest, request_id, &wire.welcome_locator),
        &Signature::from_bytes(&wire.signature)?,
    )?;
    Ok(wire.welcome_locator)
}

fn transcript(ticket_digest: [u8; 32], request_id: [u8; 32], welcome_locator: &[u8]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(WELCOME_DOMAIN.len() + 4 + 64 + 4 + welcome_locator.len());
    bytes.extend_from_slice(WELCOME_DOMAIN);
    bytes.extend_from_slice(&WELCOME_VERSION.to_be_bytes());
    bytes.extend_from_slice(&ticket_digest);
    bytes.extend_from_slice(&request_id);
    bytes.extend_from_slice(&(welcome_locator.len() as u32).to_be_bytes());
    bytes.extend_from_slice(welcome_locator);
    bytes
}

fn aad(ticket_digest: [u8; 32], request_id: [u8; 32]) -> [u8; 64] {
    let mut aad = [0; 64];
    aad[..32].copy_from_slice(&ticket_digest);
    aad[32..].copy_from_slice(&request_id);
    aad
}

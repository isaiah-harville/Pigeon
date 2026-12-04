use prost::Message;
use sha2::{Digest, Sha256};

use super::{GroupInviteMode, GroupInviteTicket, MAX_TICKET_BYTES, TICKET_VERSION};
use crate::Error;
use crate::group::GroupId;
use crate::identity::SigningPublicKey;
use crate::wire::{MAX_RELAY_URL_BYTES, check_version, decode_bounded, fixed, proto};

impl GroupInviteTicket {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        group_id: GroupId,
        coordination_id: [u8; 32],
        coordinator_public_key: SigningPublicKey,
        relay_url: String,
        inbox_address: SigningPublicKey,
        inbox_curve_identity_key: [u8; 32],
        inbox_fallback_prekey: [u8; 32],
        mode: GroupInviteMode,
        expires_at_ms: i64,
    ) -> Result<Self, Error> {
        let mut bearer_secret = [0; 32];
        getrandom::getrandom(&mut bearer_secret).map_err(|_| Error::Entropy)?;
        let ticket = Self {
            group_id,
            coordination_id,
            coordinator_public_key,
            relay_url,
            inbox_address,
            inbox_curve_identity_key,
            inbox_fallback_prekey,
            bearer_secret,
            expires_at_ms,
            mode,
        };
        ticket.validate_fields()?;
        Ok(ticket)
    }

    pub fn validate(&self, now_ms: i64) -> Result<(), Error> {
        self.validate_fields()?;
        if now_ms >= self.expires_at_ms {
            return Err(Error::MalformedBundle);
        }
        Ok(())
    }

    fn validate_fields(&self) -> Result<(), Error> {
        if self.expires_at_ms <= 0
            || self.coordination_id == [0; 32]
            || self.inbox_curve_identity_key == [0; 32]
            || self.inbox_fallback_prekey == [0; 32]
            || self.bearer_secret == [0; 32]
            || self.relay_url.len() > MAX_RELAY_URL_BYTES
            || !(self.relay_url.starts_with("wss://") || self.relay_url.starts_with("https://"))
            || self.relay_url.contains(['#', '?', '@'])
        {
            return Err(Error::MalformedBundle);
        }
        Ok(())
    }

    pub fn group_id(&self) -> GroupId {
        self.group_id
    }

    pub fn coordination_id(&self) -> [u8; 32] {
        self.coordination_id
    }

    pub fn coordinator_public_key(&self) -> SigningPublicKey {
        self.coordinator_public_key
    }

    pub fn relay_url(&self) -> &str {
        &self.relay_url
    }

    pub fn inbox_address(&self) -> SigningPublicKey {
        self.inbox_address
    }

    pub fn inbox_curve_identity_key(&self) -> [u8; 32] {
        self.inbox_curve_identity_key
    }

    pub fn inbox_fallback_prekey(&self) -> [u8; 32] {
        self.inbox_fallback_prekey
    }

    pub fn bearer_secret(&self) -> [u8; 32] {
        self.bearer_secret
    }

    pub fn expires_at_ms(&self) -> i64 {
        self.expires_at_ms
    }

    pub fn mode(&self) -> GroupInviteMode {
        self.mode
    }

    pub fn digest(&self) -> [u8; 32] {
        Sha256::digest(self.encode()).into()
    }

    pub fn encode(&self) -> Vec<u8> {
        proto::GroupInviteTicket {
            version: TICKET_VERSION,
            group_id: self.group_id.as_bytes().to_vec(),
            coordination_id: self.coordination_id.to_vec(),
            coordinator_public_key: self.coordinator_public_key.to_vec(),
            relay_url: self.relay_url.clone(),
            inbox_address: self.inbox_address.to_vec(),
            inbox_curve_identity_key: self.inbox_curve_identity_key.to_vec(),
            inbox_fallback_prekey: self.inbox_fallback_prekey.to_vec(),
            bearer_secret: self.bearer_secret.to_vec(),
            expires_at_ms: self.expires_at_ms,
            mode: match self.mode {
                GroupInviteMode::Public => proto::GroupInviteMode::Public as i32,
                GroupInviteMode::Private => proto::GroupInviteMode::Private as i32,
            },
        }
        .encode_to_vec()
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, Error> {
        let wire: proto::GroupInviteTicket = decode_bounded(
            bytes,
            MAX_TICKET_BYTES,
            Error::ResourceLimit("group invite ticket bytes"),
            Error::Serialization,
        )?;
        if wire.encode_to_vec() != bytes {
            return Err(Error::MalformedBundle);
        }
        check_version("group invite ticket", wire.version, TICKET_VERSION)?;
        let mode = match proto::GroupInviteMode::try_from(wire.mode) {
            Ok(proto::GroupInviteMode::Public) => GroupInviteMode::Public,
            Ok(proto::GroupInviteMode::Private) => GroupInviteMode::Private,
            _ => return Err(Error::MalformedBundle),
        };
        let ticket = Self {
            group_id: GroupId::from_bytes(fixed(&wire.group_id, Error::MalformedBundle)?),
            coordination_id: fixed(&wire.coordination_id, Error::MalformedBundle)?,
            coordinator_public_key: SigningPublicKey::from_bytes(&wire.coordinator_public_key)
                .map_err(|_| Error::MalformedBundle)?,
            relay_url: wire.relay_url,
            inbox_address: SigningPublicKey::from_bytes(&wire.inbox_address)
                .map_err(|_| Error::MalformedBundle)?,
            inbox_curve_identity_key: fixed(
                &wire.inbox_curve_identity_key,
                Error::MalformedBundle,
            )?,
            inbox_fallback_prekey: fixed(&wire.inbox_fallback_prekey, Error::MalformedBundle)?,
            bearer_secret: fixed(&wire.bearer_secret, Error::MalformedBundle)?,
            expires_at_ms: wire.expires_at_ms,
            mode,
        };
        ticket.validate_fields()?;
        Ok(ticket)
    }
}

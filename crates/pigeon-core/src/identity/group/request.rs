use prost::Message;

use super::super::{IdentityPurpose, SecureIdentity, Signature, SigningPublicKey};
use crate::Error;
use crate::directory::PinnedDirectory;
use crate::group::GroupId;
use crate::wire::{MAX_MLS_OBJECT_BYTES, check_version, decode_bounded, fixed, proto};

const JOIN_REQUEST_VERSION: u32 = 2;
const JOIN_REQUEST_DOMAIN: &[u8] = b"pigeon.identity.group-join-request.v2";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupJoinRequest {
    group_id: GroupId,
    coordination_id: [u8; 32],
    requester_identity: SigningPublicKey,
    owner_identity: SigningPublicKey,
    relay_url: String,
    signature: Signature,
    directory: String,
}

impl GroupJoinRequest {
    pub fn create(
        identity: &impl SecureIdentity,
        group_id: GroupId,
        coordination_id: [u8; 32],
        relay_url: impl Into<String>,
    ) -> Result<Self, Error> {
        let owner_identity = identity.ensure_public_key(IdentityPurpose::Root)?;
        Self::create_for_owner(
            identity,
            owner_identity,
            group_id,
            coordination_id,
            relay_url,
        )
    }

    pub fn create_for_owner(
        identity: &impl SecureIdentity,
        owner_identity: SigningPublicKey,
        group_id: GroupId,
        coordination_id: [u8; 32],
        relay_url: impl Into<String>,
    ) -> Result<Self, Error> {
        let requester_identity = identity.ensure_public_key(IdentityPurpose::Root)?;
        let relay_url = relay_url.into();
        validate_relay_url(&relay_url)?;
        let signature = identity.sign(
            IdentityPurpose::Root,
            &join_request_transcript(
                group_id,
                coordination_id,
                requester_identity,
                owner_identity,
                &relay_url,
            ),
        )?;
        Ok(Self {
            group_id,
            coordination_id,
            requester_identity,
            owner_identity,
            relay_url,
            signature,
            directory: String::new(),
        })
    }

    /// Asks for a member of a group of persons, whose accounts are `directory`'s.
    pub(crate) fn in_directory(mut self, directory: Option<&PinnedDirectory>) -> Self {
        self.directory = directory.map_or_else(String::new, |pinned| pinned.name().to_owned());
        self
    }

    /// The directory the group's accounts belong to, or empty.
    pub(crate) fn directory(&self) -> &str {
        &self.directory
    }

    pub fn verify(&self) -> Result<(), Error> {
        validate_relay_url(&self.relay_url)?;
        self.requester_identity.verify(
            &join_request_transcript(
                self.group_id,
                self.coordination_id,
                self.requester_identity,
                self.owner_identity,
                &self.relay_url,
            ),
            &self.signature,
        )
    }

    pub fn group_id(&self) -> GroupId {
        self.group_id
    }

    pub fn coordination_id(&self) -> [u8; 32] {
        self.coordination_id
    }

    pub fn requester_identity(&self) -> SigningPublicKey {
        self.requester_identity
    }

    pub fn owner_identity(&self) -> SigningPublicKey {
        self.owner_identity
    }

    pub fn relay_url(&self) -> &str {
        &self.relay_url
    }

    pub fn encode(&self) -> Vec<u8> {
        proto::GroupJoinRequest {
            version: JOIN_REQUEST_VERSION,
            group_id: self.group_id.as_bytes().to_vec(),
            coordination_id: self.coordination_id.to_vec(),
            requester_identity: self.requester_identity.to_vec(),
            owner_identity: self.owner_identity.to_vec(),
            relay_url: self.relay_url.clone(),
            signature: self.signature.to_vec(),
            directory: self.directory.clone(),
        }
        .encode_to_vec()
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, Error> {
        let request: proto::GroupJoinRequest = decode_bounded(
            bytes,
            MAX_MLS_OBJECT_BYTES,
            Error::ResourceLimit("group join request bytes"),
            Error::MalformedBundle,
        )?;
        check_version("group join request", request.version, JOIN_REQUEST_VERSION)?;
        let request = Self {
            group_id: GroupId::from_bytes(fixed(&request.group_id, Error::InvalidKey)?),
            coordination_id: fixed(&request.coordination_id, Error::InvalidKey)?,
            requester_identity: SigningPublicKey::from_bytes(&request.requester_identity)?,
            owner_identity: SigningPublicKey::from_bytes(&request.owner_identity)?,
            relay_url: request.relay_url,
            signature: Signature::from_bytes(&request.signature)?,
            directory: request.directory,
        };
        request.verify()?;
        Ok(request)
    }
}

fn join_request_transcript(
    group_id: GroupId,
    coordination_id: [u8; 32],
    requester_identity: SigningPublicKey,
    owner_identity: SigningPublicKey,
    relay_url: &str,
) -> Vec<u8> {
    let mut transcript = Vec::with_capacity(
        JOIN_REQUEST_DOMAIN.len()
            + 8
            + 32 * 2
            + 2 * crate::identity::SIGNING_PUBLIC_KEY_BYTES
            + relay_url.len(),
    );
    transcript.extend_from_slice(JOIN_REQUEST_DOMAIN);
    transcript.extend_from_slice(&JOIN_REQUEST_VERSION.to_be_bytes());
    transcript.extend_from_slice(group_id.as_bytes());
    transcript.extend_from_slice(&coordination_id);
    transcript.extend_from_slice(requester_identity.as_bytes());
    transcript.extend_from_slice(owner_identity.as_bytes());
    transcript.extend_from_slice(&(relay_url.len() as u32).to_be_bytes());
    transcript.extend_from_slice(relay_url.as_bytes());
    transcript
}

fn validate_relay_url(relay_url: &str) -> Result<(), Error> {
    if !crate::identity::is_tls_relay_url(relay_url) {
        return Err(Error::MalformedBundle);
    }
    Ok(())
}

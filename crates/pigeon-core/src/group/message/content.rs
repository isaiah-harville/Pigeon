// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! The MLS application payload of a group message: its outer ciphertext and
//! the authenticated content inside it.

use prost::Message;

use super::{GroupApplication, GroupMessageId, message_id};
use crate::Error;
use crate::group::GroupId;
use crate::identity::{MemberId, SigningPublicKey};
use crate::wire::{
    GROUP_ID_BYTES, MAX_GROUP_CONTENT_BYTES, MAX_MLS_OBJECT_BYTES, PROTOCOL_VERSION,
    decode_bounded, fixed, proto,
};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GroupCiphertext {
    group_id: GroupId,
    epoch: u64,
    message_id: GroupMessageId,
    ciphertext: Vec<u8>,
}

impl GroupCiphertext {
    pub(crate) fn new(
        group_id: GroupId,
        epoch: u64,
        message_id: GroupMessageId,
        ciphertext: Vec<u8>,
    ) -> Self {
        Self {
            group_id,
            epoch,
            message_id,
            ciphertext,
        }
    }

    pub fn group_id(&self) -> GroupId {
        self.group_id
    }

    pub fn epoch(&self) -> u64 {
        self.epoch
    }

    pub fn message_id(&self) -> GroupMessageId {
        self.message_id
    }

    pub(crate) fn ciphertext(&self) -> &[u8] {
        &self.ciphertext
    }

    pub fn encode(&self) -> Vec<u8> {
        proto::GroupApplicationCiphertext {
            version: PROTOCOL_VERSION,
            group_id: self.group_id.as_bytes().to_vec(),
            epoch: self.epoch,
            message_id: self.message_id.as_bytes().to_vec(),
            ciphertext: self.ciphertext.clone(),
        }
        .encode_to_vec()
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, Error> {
        let wire: proto::GroupApplicationCiphertext = decode_bounded(
            bytes,
            MAX_MLS_OBJECT_BYTES,
            Error::ResourceLimit("group ciphertext bytes"),
            Error::Serialization,
        )?;
        if wire.version != PROTOCOL_VERSION
            || wire.group_id.len() != GROUP_ID_BYTES
            || wire.ciphertext.len() > MAX_MLS_OBJECT_BYTES
        {
            return Err(Error::Serialization);
        }
        Ok(Self {
            group_id: GroupId::from_bytes(fixed(&wire.group_id, Error::Serialization)?),
            epoch: wire.epoch,
            message_id: message_id(&wire.message_id)?,
            ciphertext: wire.ciphertext,
        })
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AuthenticatedGroupMessage {
    group_id: GroupId,
    epoch: u64,
    sender_identity: SigningPublicKey,
    message_id: GroupMessageId,
    application: GroupApplication,
    reads_linked_devices: bool,
}

impl AuthenticatedGroupMessage {
    pub fn group_id(&self) -> GroupId {
        self.group_id
    }

    pub fn epoch(&self) -> u64 {
        self.epoch
    }

    pub fn sender_identity(&self) -> SigningPublicKey {
        self.sender_identity
    }

    pub fn message_id(&self) -> GroupMessageId {
        self.message_id
    }

    pub fn application(&self) -> &GroupApplication {
        &self.application
    }

    pub(crate) fn reads_linked_devices(&self) -> bool {
        self.reads_linked_devices
    }
}

pub(crate) fn encode_content(
    group_id: GroupId,
    epoch: u64,
    sender_identity: SigningPublicKey,
    message_id: GroupMessageId,
    application: GroupApplication,
    reads_linked_devices: bool,
) -> Result<Vec<u8>, Error> {
    let sender_timestamp_ms = application.sender_timestamp_ms();
    let content = proto::GroupApplicationContent {
        version: PROTOCOL_VERSION,
        group_id: group_id.as_bytes().to_vec(),
        epoch,
        sender_identity: sender_identity.to_vec(),
        message_id: message_id.as_bytes().to_vec(),
        sender_timestamp_ms,
        body: Some(application.into_proto()?),
        reads_linked_devices,
    };
    let bytes = content.encode_to_vec();
    if bytes.len() > MAX_GROUP_CONTENT_BYTES {
        return Err(Error::ResourceLimit("group application bytes"));
    }
    Ok(bytes)
}

/// Decodes application content whose MLS sender leaf has the credential
/// `authenticated_sender`. The content names the sender's root key, which must
/// hash to that member id.
pub(crate) fn decode_content(
    bytes: &[u8],
    outer: &GroupCiphertext,
    authenticated_sender: MemberId,
) -> Result<AuthenticatedGroupMessage, Error> {
    let content: proto::GroupApplicationContent = decode_bounded(
        bytes,
        MAX_GROUP_CONTENT_BYTES,
        Error::ResourceLimit("group application bytes"),
        Error::Serialization,
    )?;
    let group_id = GroupId::from_bytes(fixed(&content.group_id, Error::Serialization)?);
    let sender_identity =
        SigningPublicKey::from_bytes(&content.sender_identity).map_err(|_| Error::Serialization)?;
    let message_id = message_id(&content.message_id)?;
    if content.version != PROTOCOL_VERSION
        || group_id != outer.group_id
        || content.epoch != outer.epoch
        || message_id != outer.message_id
        || MemberId::of(&sender_identity) != authenticated_sender
    {
        return Err(Error::InvalidSignature);
    }
    let application = GroupApplication::from_proto(
        content.body.ok_or(Error::MalformedBundle)?,
        content.sender_timestamp_ms,
    )?;
    Ok(AuthenticatedGroupMessage {
        group_id,
        epoch: content.epoch,
        sender_identity,
        message_id,
        application,
        reads_linked_devices: content.reads_linked_devices,
    })
}

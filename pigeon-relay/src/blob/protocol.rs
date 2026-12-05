// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! Blob protocol 1: JSON text frames on `/blob/ws`, with each blob in the
//! binary frame that follows a `put_mailbox`, `put_group`, or `blob` frame.
//! Locators, addresses, and ids are lowercase hex; the signature is base64.

use serde::{Deserialize, Serialize};

use crate::mailbox::protocol::RELAY_VERSION;
use crate::mailbox::store::parse_address;
use crate::signing::Signature;

pub const BLOB_PROTOCOL_VERSION: u32 = 1;

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum BlobClientMsg {
    Hello {
        min_protocol_version: u32,
        max_protocol_version: u32,
    },
    PutMailbox(PutMailboxWire),
    PutGroup(PutGroupWire),
    Get {
        locator: String,
    },
}

#[derive(Debug, Deserialize)]
pub struct PutMailboxWire {
    locator: String,
    recipient: String,
    size: u64,
}

#[derive(Debug, Deserialize)]
pub struct PutGroupWire {
    locator: String,
    coordination_id: String,
    capability_id: String,
    readers: u32,
    signature: String,
    size: u64,
}

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum BlobServerMsg {
    Compatible {
        protocol_version: u32,
        relay_version: String,
        min_protocol_version: u32,
        max_protocol_version: u32,
    },
    Incompatible {
        relay_version: String,
        min_protocol_version: u32,
        max_protocol_version: u32,
    },
    Stored {
        locator: String,
    },
    /// The blob's bytes follow in the next binary frame.
    Blob {
        locator: String,
        size: u64,
    },
    Missing {
        locator: String,
    },
    /// Names at most the locator the request gave, never an address or
    /// content.
    Error {
        #[serde(skip_serializing_if = "Option::is_none")]
        locator: Option<String>,
        reason: Reason,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    Rejected,
    AtCapacity,
    Unauthorized,
    Protocol,
}

pub fn hello_reply(min_protocol_version: u32, max_protocol_version: u32) -> BlobServerMsg {
    if min_protocol_version <= BLOB_PROTOCOL_VERSION
        && max_protocol_version >= BLOB_PROTOCOL_VERSION
    {
        BlobServerMsg::Compatible {
            protocol_version: BLOB_PROTOCOL_VERSION,
            relay_version: RELAY_VERSION.into(),
            min_protocol_version: BLOB_PROTOCOL_VERSION,
            max_protocol_version: BLOB_PROTOCOL_VERSION,
        }
    } else {
        BlobServerMsg::Incompatible {
            relay_version: RELAY_VERSION.into(),
            min_protocol_version: BLOB_PROTOCOL_VERSION,
            max_protocol_version: BLOB_PROTOCOL_VERSION,
        }
    }
}

pub fn error(locator: Option<&[u8; 32]>, reason: Reason) -> BlobServerMsg {
    BlobServerMsg::Error {
        locator: locator.map(hex::encode),
        reason,
    }
}

/// A put header whose fields parsed, waiting for its blob.
#[derive(Debug)]
pub struct PutHeader {
    pub locator: [u8; 32],
    pub size: u64,
    pub target: PutTarget,
}

#[derive(Debug)]
pub enum PutTarget {
    Mailbox([u8; 32]),
    Group(Box<GroupPut>),
}

#[derive(Debug)]
pub struct GroupPut {
    pub coordination_id: [u8; 32],
    pub capability_id: [u8; 32],
    pub readers: u32,
    pub signature: Signature,
}

/// A header whose fields do not parse still takes the next binary frame, so
/// every request gets exactly one reply. `Err` keeps the locator, if it parsed.
pub type PendingPut = Result<PutHeader, Option<[u8; 32]>>;

impl PutMailboxWire {
    pub fn parse(self) -> PendingPut {
        let locator = decode_fixed(&self.locator).ok_or(None)?;
        let recipient = parse_address(&self.recipient).ok_or(Some(locator))?;
        Ok(PutHeader {
            locator,
            size: self.size,
            target: PutTarget::Mailbox(recipient),
        })
    }
}

impl PutGroupWire {
    pub fn parse(self) -> PendingPut {
        let locator = decode_fixed(&self.locator).ok_or(None)?;
        let group = (|| {
            Some(Box::new(GroupPut {
                coordination_id: decode_fixed(&self.coordination_id)?,
                capability_id: decode_fixed(&self.capability_id)?,
                readers: self.readers,
                signature: Signature::from_base64(&self.signature)?,
            }))
        })()
        .ok_or(Some(locator))?;
        Ok(PutHeader {
            locator,
            size: self.size,
            target: PutTarget::Group(group),
        })
    }
}

pub fn decode_fixed(encoded: &str) -> Option<[u8; 32]> {
    if encoded.len() != 64 {
        return None;
    }
    hex::decode(encoded).ok()?.try_into().ok()
}

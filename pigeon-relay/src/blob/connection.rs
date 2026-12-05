// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! `/blob/ws`: one frame at a time, replies in order, so a client may
//! pipeline puts. Every text frame gets exactly one reply, a put's reply
//! waits for its binary frame, and a binary frame with no put before it gets
//! a `protocol` error.

use std::net::SocketAddr;

use axum::extract::{ConnectInfo, FromRef, Request, State};
use axum::response::IntoResponse;

use super::protocol::{
    error, hello_reply, BlobClientMsg, BlobServerMsg, GroupPut, PendingPut, PutTarget, Reason,
};
use super::{Blob, PutError, Scope, Service};
use crate::app::AppState;
use crate::clock::now;
use crate::group;
use crate::group::protocol::verify_blob_put;
use crate::group::store::StoreError;
use crate::limits::{MAX_BLOB_BYTES, MAX_BLOB_TEXT_FRAME_BYTES};
use crate::socket::{Frame, FrameLimits, Message, Socket, SocketLimits, Upgraded};

/// Text frames stay small; only the frame after a put header may be a blob.
const BLOB_FRAMES: FrameLimits = FrameLimits {
    before_auth: MAX_BLOB_TEXT_FRAME_BYTES,
    after_auth: MAX_BLOB_BYTES,
};

/// The bytes of one blob frame: its payload and a masked client frame header
/// with a 64-bit length.
const BLOB_FRAME_READ_BYTES: usize = MAX_BLOB_BYTES + 14;

/// Replies a connection may queue, so a client that pipelines `get`s and
/// stops reading holds a few blobs in relay memory, not hundreds.
const OUTBOUND_CAPACITY: usize = 4;

#[derive(Clone)]
pub struct ConnectionState {
    blobs: Service,
    group: group::Service,
    sockets: SocketLimits,
}

impl FromRef<AppState> for ConnectionState {
    fn from_ref(state: &AppState) -> Self {
        Self {
            blobs: state.blobs.clone(),
            group: state.group.clone(),
            sockets: state.sockets.clone(),
        }
    }
}

enum Outbound {
    Reply(BlobServerMsg),
    Bytes(Vec<u8>),
}

fn encode(outbound: Outbound) -> Option<Message> {
    match outbound {
        Outbound::Reply(message) => serde_json::to_string(&message).ok().map(Message::Text),
        Outbound::Bytes(bytes) => Some(Message::Binary(bytes)),
    }
}

pub async fn ws_handler(
    State(state): State<ConnectionState>,
    connection: Option<ConnectInfo<SocketAddr>>,
    request: Request,
) -> impl IntoResponse {
    let sockets = state.sockets.clone();
    sockets.upgrade(request, connection, BLOB_FRAMES, move |socket, _| {
        handle_socket(socket, state)
    })
}

async fn handle_socket(upgraded: Upgraded, state: ConnectionState) {
    let (mut socket, tx) = Socket::split_encoded(upgraded, OUTBOUND_CAPACITY, encode);
    let mut negotiated = false;
    let mut pending: Option<PendingPut> = None;
    loop {
        let limit = if pending.is_some() {
            BLOB_FRAME_READ_BYTES
        } else {
            MAX_BLOB_TEXT_FRAME_BYTES
        };
        let Some(frame) = socket.next_frame(limit, negotiated).await else {
            return;
        };
        let replies = match (pending.take(), frame) {
            (Some(put), Frame::Binary(bytes)) => vec![Outbound::Reply(store(&state, put, bytes))],
            (Some(put), Frame::Text(text)) => {
                let locator = match put {
                    Ok(header) => Some(header.locator),
                    Err(locator) => locator,
                };
                let mut replies = vec![Outbound::Reply(error(locator.as_ref(), Reason::Protocol))];
                replies.extend(handle_text(&state, &mut negotiated, &mut pending, &text));
                replies
            }
            (None, Frame::Binary(_)) => vec![Outbound::Reply(error(None, Reason::Protocol))],
            (None, Frame::Text(text)) => handle_text(&state, &mut negotiated, &mut pending, &text),
        };
        for reply in replies {
            if tx.send(reply).await.is_err() {
                return;
            }
        }
    }
}

fn handle_text(
    state: &ConnectionState,
    negotiated: &mut bool,
    pending: &mut Option<PendingPut>,
    text: &str,
) -> Vec<Outbound> {
    let message = match serde_json::from_str::<BlobClientMsg>(text) {
        Ok(message) if text.len() <= MAX_BLOB_TEXT_FRAME_BYTES => message,
        _ => return vec![Outbound::Reply(error(None, Reason::Protocol))],
    };
    let reply = match message {
        BlobClientMsg::Hello {
            min_protocol_version,
            max_protocol_version,
        } if !*negotiated => {
            let reply = hello_reply(min_protocol_version, max_protocol_version);
            *negotiated = matches!(reply, BlobServerMsg::Compatible { .. });
            reply
        }
        BlobClientMsg::Hello { .. } => error(None, Reason::Protocol),
        _ if !*negotiated => error(None, Reason::Protocol),
        BlobClientMsg::PutMailbox(put) => {
            *pending = Some(put.parse());
            return Vec::new();
        }
        BlobClientMsg::PutGroup(put) => {
            *pending = Some(put.parse());
            return Vec::new();
        }
        BlobClientMsg::Get { locator } => return get(state, &locator),
    };
    vec![Outbound::Reply(reply)]
}

fn get(state: &ConnectionState, locator: &str) -> Vec<Outbound> {
    let Some(locator) = super::protocol::decode_fixed(locator) else {
        return vec![Outbound::Reply(error(None, Reason::Protocol))];
    };
    match state.blobs.fetch(locator, now()) {
        Some(bytes) => vec![
            Outbound::Reply(BlobServerMsg::Blob {
                locator: hex::encode(locator),
                size: bytes.len() as u64,
            }),
            Outbound::Bytes(bytes),
        ],
        None => vec![Outbound::Reply(BlobServerMsg::Missing {
            locator: hex::encode(locator),
        })],
    }
}

fn store(state: &ConnectionState, put: PendingPut, bytes: Vec<u8>) -> BlobServerMsg {
    let header = match put {
        Ok(header) => header,
        Err(locator) => return error(locator.as_ref(), Reason::Protocol),
    };
    let locator = Some(&header.locator);
    let (scope, readers) = match &header.target {
        PutTarget::Mailbox(address) => (Scope::Mailbox(*address), 1),
        PutTarget::Group(put) => {
            if let Err(reason) = authorize(&state.group, put, &header.locator) {
                return error(locator, reason);
            }
            (Scope::Group(put.coordination_id), put.readers)
        }
    };
    let Ok(blob) = Blob::verify(header.locator, header.size, bytes) else {
        return error(locator, Reason::Rejected);
    };
    match state.blobs.put(scope, &blob, readers, now()) {
        Ok(()) => BlobServerMsg::Stored {
            locator: hex::encode(header.locator),
        },
        Err(PutError::Rejected) => error(locator, Reason::Rejected),
        Err(PutError::AtCapacity) => error(locator, Reason::AtCapacity),
    }
}

/// The signer must be a current appending capability of the group, found
/// with the same lookup and checks as an append. A valid signature activates
/// an idle group, as answering the capability challenge does.
fn authorize(group: &group::Service, put: &GroupPut, locator: &[u8; 32]) -> Result<(), Reason> {
    let capability = group.store.lock().unwrap().resolve_capability(
        put.coordination_id,
        put.capability_id,
        now(),
    );
    let Some(capability) = capability else {
        return Err(Reason::Unauthorized);
    };
    if !verify_blob_put(&capability, locator, put.readers, &put.signature) {
        return Err(Reason::Unauthorized);
    }
    let mut store = group.store.lock().unwrap();
    match store.activate(&capability, now()) {
        Err(StoreError::AtCapacity) => Err(Reason::AtCapacity),
        Err(_) => Err(Reason::Unauthorized),
        Ok(()) if store.can_append(&capability) => Ok(()),
        Ok(()) => Err(Reason::Unauthorized),
    }
}

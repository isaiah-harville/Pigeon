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
    BlobClientMsg, BlobServerMsg, GroupPut, PendingPut, PutTarget, Reason, error, hello_reply,
};
use super::{Blob, PutError, Scope, Service};
use crate::app::AppState;
use crate::clock::now;
use crate::group;
use crate::group::protocol::verify_blob_put;
use crate::group::store::StoreError;
use crate::limits::{MAX_BLOB_BYTES, MAX_BLOB_TEXT_FRAME_BYTES, MAX_DIRECT_READERS};
use crate::socket::outbound::{Closed, Outbox, SMALL_FRAME_BYTES};
use crate::socket::{Frame, FrameLimits, Socket, SocketLimits, Upgraded};
use crate::source::Source;

/// Text frames stay small; only the frame after a put header may be a blob.
const BLOB_FRAMES: FrameLimits = FrameLimits {
    before_auth: MAX_BLOB_TEXT_FRAME_BYTES,
    after_auth: MAX_BLOB_BYTES,
    idle: None,
};

/// The bytes of one blob frame: its payload and a masked client frame header
/// with a 64-bit length.
const BLOB_FRAME_READ_BYTES: usize = MAX_BLOB_BYTES + 14;

/// Room for a `get`'s reply: the blob and the `blob` frame before it.
const BLOB_REPLY_BYTES: usize = MAX_BLOB_BYTES + SMALL_FRAME_BYTES;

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

pub async fn ws_handler(
    State(state): State<ConnectionState>,
    connection: Option<ConnectInfo<SocketAddr>>,
    request: Request,
) -> impl IntoResponse {
    let sockets = state.sockets.clone();
    sockets.upgrade(request, connection, BLOB_FRAMES, move |socket, source| {
        handle_socket(socket, state, source)
    })
}

async fn handle_socket(upgraded: Upgraded, state: ConnectionState, source: Source) {
    let (mut socket, outbox) = Socket::split(upgraded);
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
        let put = pending.take();
        let answered = match frame {
            Frame::Binary(bytes) => {
                let reply = match put {
                    Some(put) => store(&state, &source, put, bytes),
                    None => error(None, Reason::Protocol),
                };
                outbox.send(&reply).await
            }
            Frame::Text(text) => {
                let abandoned = put.map(|put| match put {
                    Ok(header) => Some(header.locator),
                    Err(locator) => locator,
                });
                answer_text(
                    &state,
                    &outbox,
                    &mut negotiated,
                    &mut pending,
                    abandoned,
                    &text,
                )
                .await
            }
        };
        if answered.is_err() {
            return;
        }
    }
}

/// `abandoned` is the put this text frame arrived in place of the blob for.
async fn answer_text(
    state: &ConnectionState,
    outbox: &Outbox,
    negotiated: &mut bool,
    pending: &mut Option<PendingPut>,
    abandoned: Option<Option<[u8; 32]>>,
    text: &str,
) -> Result<(), Closed> {
    if let Some(locator) = abandoned {
        outbox
            .send(&error(locator.as_ref(), Reason::Protocol))
            .await?;
    }
    let message = match serde_json::from_str::<BlobClientMsg>(text) {
        Ok(message) if text.len() <= MAX_BLOB_TEXT_FRAME_BYTES => message,
        _ => return outbox.send(&error(None, Reason::Protocol)).await,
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
            return Ok(());
        }
        BlobClientMsg::PutGroup(put) => {
            *pending = Some(put.parse());
            return Ok(());
        }
        BlobClientMsg::Get { locator } => return get(state, outbox, &locator).await,
    };
    outbox.send(&reply).await
}

/// Waits for room before it reads the blob, so a fetch is spent only on a
/// client that is taking what it asked for.
async fn get(state: &ConnectionState, outbox: &Outbox, locator: &str) -> Result<(), Closed> {
    let Some(locator) = super::protocol::decode_fixed(locator) else {
        return outbox.send(&error(None, Reason::Protocol)).await;
    };
    let room = outbox.reserve(BLOB_REPLY_BYTES).await?;
    let Some(bytes) = state.blobs.fetch(locator, now()) else {
        let locator = hex::encode(locator);
        return outbox
            .send_in(room, &BlobServerMsg::Missing { locator })
            .await;
    };
    let header = BlobServerMsg::Blob {
        locator: hex::encode(locator),
        size: bytes.len() as u64,
    };
    outbox.send(&header).await?;
    outbox.send_bytes_in(room, bytes).await
}

fn store(
    state: &ConnectionState,
    source: &Source,
    put: PendingPut,
    bytes: Vec<u8>,
) -> BlobServerMsg {
    let header = match put {
        Ok(header) => header,
        Err(locator) => return error(locator.as_ref(), Reason::Protocol),
    };
    let locator = Some(&header.locator);
    let (scope, readers) = match &header.target {
        PutTarget::Mailbox(address) => (Scope::Mailbox(*address), MAX_DIRECT_READERS),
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
    match state.blobs.put(source, scope, &blob, readers, now()) {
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

// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! Attachments through the client's attachment API, over a real relay's
//! `/blob/ws`: upload, send with the message, receive, and fetch.

use std::io::Cursor;

use pigeon_client::attachment::{Attachment, AttachmentError, AttachmentMetadata};
use pigeon_client::client::Draft;
use pigeon_client::event::EventBody;

use crate::Peer;

/// `size` bytes that differ from chunk to chunk, so a reordered or
/// truncated fetch cannot match.
pub fn content(size: usize) -> Vec<u8> {
    (0..size)
        .map(|index| (index % 251) as u8 ^ (index >> 20) as u8)
        .collect()
}

pub fn file(media_type: &str, name: &str) -> AttachmentMetadata {
    AttachmentMetadata {
        media_type: media_type.into(),
        file_name: Some(name.into()),
        ..AttachmentMetadata::default()
    }
}

fn block_on<T>(work: impl std::future::Future<Output = T>) -> T {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("start a runtime")
        .block_on(work)
}

/// Uploads `bytes` for the contact `to`, then sends it with `text`. Returns
/// the message id and the attachment.
pub fn send(
    peer: &Peer,
    to: &str,
    text: &str,
    bytes: &[u8],
    metadata: &AttachmentMetadata,
) -> (String, Attachment) {
    let contact = peer.contact(to);
    let attachment = block_on(peer.attachments().upload_to_contact(
        &contact,
        &mut Cursor::new(bytes),
        metadata,
    ))
    .unwrap_or_else(|error| panic!("{}: upload for {to}: {error}", peer.name()));
    let id = peer
        .client()
        .send_message(
            &contact,
            &Draft::from(text).attaching(vec![attachment.clone()]),
            None,
            None,
        )
        .expect("send the message");
    peer.kick();
    (id, attachment)
}

/// Uploads `bytes` to the group's relay, then sends it to the group with
/// `text`. Returns the message id and the attachment.
pub fn send_to_group(
    peer: &Peer,
    group: &str,
    text: &str,
    bytes: &[u8],
    metadata: &AttachmentMetadata,
) -> (String, Attachment) {
    let attachment = block_on(peer.attachments().upload_to_group(
        group,
        &mut Cursor::new(bytes),
        metadata,
    ))
    .unwrap_or_else(|error| panic!("{}: group upload: {error}", peer.name()));
    let id = peer
        .client()
        .send_group_message(
            group,
            &Draft::from(text).attaching(vec![attachment.clone()]),
            None,
            None,
        )
        .expect("send the group message");
    peer.kick();
    (id, attachment)
}

/// Fetches and opens `attachment`.
pub fn fetch(peer: &Peer, attachment: &Attachment) -> Result<Vec<u8>, AttachmentError> {
    let mut sink = Vec::new();
    block_on(peer.attachments().fetch(attachment, &mut sink))?;
    Ok(sink)
}

/// Waits for the message `id` and returns its text and attachments.
pub fn receive(peer: &mut Peer, id: &str) -> (String, Vec<Attachment>) {
    peer.expect("the message with attachments", |body| {
        message(body, id).is_some()
    });
    peer.recorded()
        .iter()
        .find_map(|event| message(&event.body, id))
        .expect("the host recorded the message it was handed")
}

fn message(body: &EventBody, id: &str) -> Option<(String, Vec<Attachment>)> {
    match body {
        EventBody::Message {
            message_id,
            text,
            attachments,
            ..
        }
        | EventBody::GroupMessage {
            message_id,
            text,
            attachments,
            ..
        } if message_id == id => Some((text.clone(), attachments.clone())),
        _ => None,
    }
}

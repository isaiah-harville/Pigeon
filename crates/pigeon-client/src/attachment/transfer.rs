// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Uploading and fetching one attachment over a [`Link`]. At most one
//! chunk's plaintext and one blob are in memory at a time.

use std::io::{Read, Seek, SeekFrom, Write};
use std::sync::Arc;

use pigeon_core::{
    wire_proto as proto, AttachmentOpener, AttachmentPointer, AttachmentSealer,
    BlobPutAuthorization, CHUNK_BYTES,
};

use super::link::{Answer, Connector, Link, Request};
use super::wire::Locator;
use super::{Attachment, AttachmentError, AttachmentMetadata};

/// Who is told how much of a transfer is done.
#[derive(Clone, Default)]
pub(crate) struct Progress(pub(super) Option<Arc<dyn Fn(u64, u64) + Send + Sync>>);

impl Progress {
    fn at(&self, moved: u64, total: u64) {
        if let Some(report) = &self.0 {
            report(moved, total);
        }
    }
}

pub(crate) type Authorize =
    Box<dyn Fn(&Locator) -> Result<BlobPutAuthorization, AttachmentError> + Send + Sync>;

/// Who a blob is charged to on the relay.
pub(crate) enum Scope {
    /// The recipient's mailbox address: one reader, no authentication.
    Mailbox { recipient: [u8; 32] },
    /// The group, for `readers` members, each put signed by `authorize`.
    Group { readers: u32, authorize: Authorize },
}

/// Seals `source` and stores every chunk on the first of `relays` that
/// takes them all, then returns the pointer naming that relay. Sealing
/// is deterministic for one key, so trying another relay stores the same
/// blobs, and a relay that already holds a blob answers `stored` again.
pub(crate) async fn upload<C: Connector>(
    connector: &C,
    relays: &[String],
    scope: &Scope,
    source: &mut (impl Read + Seek + Send),
    metadata: &AttachmentMetadata,
    progress: &Progress,
) -> Result<Attachment, AttachmentError> {
    let size = source.seek(SeekFrom::End(0))?;
    let sealer = AttachmentSealer::new(size).map_err(|_| AttachmentError::TooLarge)?;
    let first = relays.first().ok_or(AttachmentError::NoRelay)?;
    let placeholder = vec![[0; 32]; sealer.chunk_count()];
    pointer(first, &placeholder, &[0; 32], size, metadata)?;
    let mut failure = AttachmentError::NoRelay;
    for relay in relays {
        match store_on(connector, relay, scope, &sealer, source, progress).await {
            Ok(locators) => return pointer(relay, &locators, sealer.key(), size, metadata),
            Err(error @ (AttachmentError::Offline(_) | AttachmentError::Refused(_))) => {
                failure = error;
            }
            Err(error) => return Err(error),
        }
    }
    Err(failure)
}

async fn store_on<C: Connector>(
    connector: &C,
    relay: &str,
    scope: &Scope,
    sealer: &AttachmentSealer,
    source: &mut (impl Read + Seek + Send),
    progress: &Progress,
) -> Result<Vec<Locator>, AttachmentError> {
    let mut link = connector
        .connect(relay)
        .await
        .map_err(AttachmentError::Offline)?;
    source.seek(SeekFrom::Start(0))?;
    let count = sealer.chunk_count();
    let mut plaintext = Vec::with_capacity(CHUNK_BYTES.min(sealer.size() as usize));
    let mut locators = Vec::with_capacity(count);
    let mut moved = 0;
    progress.at(moved, sealer.size());
    for index in 0..count {
        plaintext.resize(chunk_len(sealer.size(), count, index), 0);
        source.read_exact(&mut plaintext)?;
        let (locator, blob) = sealer
            .seal(index, &plaintext)
            .map_err(|_| AttachmentError::TooLarge)?;
        let request = match scope {
            Scope::Mailbox { recipient } => Request::PutMailbox {
                locator,
                recipient: *recipient,
                blob: &blob,
            },
            Scope::Group { readers, authorize } => Request::PutGroup {
                locator,
                authorization: Box::new(authorize(&locator)?),
                readers: *readers,
                blob: &blob,
            },
        };
        link.send(request).await.map_err(AttachmentError::Offline)?;
        match link.answer().await.map_err(AttachmentError::Offline)? {
            Answer::Stored(stored) if stored == locator => locators.push(locator),
            Answer::Refused(_, reason) => return Err(AttachmentError::Refused(reason)),
            _ => return Err(unexpected("stored")),
        }
        moved += plaintext.len() as u64;
        progress.at(moved, sealer.size());
    }
    Ok(locators)
}

/// Gets each blob the pointer names, in order, and writes what it opens.
pub(crate) async fn fetch<C: Connector>(
    connector: &C,
    pointer: &AttachmentPointer,
    sink: &mut (impl Write + Send),
    progress: &Progress,
) -> Result<(), AttachmentError> {
    let opener = AttachmentOpener::new(pointer);
    let mut link = connector
        .connect(pointer.relay_url())
        .await
        .map_err(AttachmentError::Offline)?;
    let mut moved = 0;
    progress.at(moved, pointer.size());
    for (index, locator) in pointer.chunk_locators().iter().enumerate() {
        link.send(Request::Get { locator: *locator })
            .await
            .map_err(AttachmentError::Offline)?;
        match link.answer().await.map_err(AttachmentError::Offline)? {
            Answer::Blob(got, blob) if got == *locator => {
                let plaintext = opener
                    .open(index, &blob)
                    .map_err(|_| AttachmentError::Corrupt)?;
                sink.write_all(&plaintext)?;
                moved += plaintext.len() as u64;
                progress.at(moved, pointer.size());
            }
            Answer::Missing(got) if got == *locator => return Err(AttachmentError::Missing),
            Answer::Refused(_, reason) => return Err(AttachmentError::Refused(reason)),
            _ => return Err(unexpected("the blob")),
        }
    }
    sink.flush()?;
    Ok(())
}

/// Plaintext bytes in chunk `index` of `count`: full chunks, then the rest.
fn chunk_len(size: u64, count: usize, index: usize) -> usize {
    if index + 1 < count {
        CHUNK_BYTES
    } else {
        (size - (count as u64 - 1) * CHUNK_BYTES as u64) as usize
    }
}

fn unexpected(wanted: &str) -> AttachmentError {
    AttachmentError::Offline(format!("relay did not answer with {wanted}"))
}

/// The validated pointer for these blobs, or [`AttachmentError::Invalid`].
fn pointer(
    relay_url: &str,
    locators: &[Locator],
    key: &[u8; 32],
    size: u64,
    metadata: &AttachmentMetadata,
) -> Result<Attachment, AttachmentError> {
    let encoded = proto::AttachmentPointer {
        relay_url: relay_url.to_owned(),
        chunk_locators: locators.iter().map(|locator| locator.to_vec()).collect(),
        key: key.to_vec(),
        size,
        media_type: metadata.media_type.clone(),
        file_name: metadata.file_name.clone().unwrap_or_default(),
        width: metadata.width,
        height: metadata.height,
        duration_ms: metadata.duration_ms,
        thumbnail: metadata.thumbnail.clone(),
    };
    AttachmentPointer::from_proto(&encoded)
        .map(Attachment::of)
        .map_err(|_| AttachmentError::Invalid)
}

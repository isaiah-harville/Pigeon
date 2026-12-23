// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! History's own copies of attachments. A copy is sealed again under a fresh
//! key, so its chunks share no bytes with the relay's, and it is still there
//! after the relay's 30 days.

use std::io::{Read, Write};
use std::path::Path;

use pigeon_core::{
    AttachmentOpener, AttachmentPointer, AttachmentSealer, CHUNK_BYTES, blob_locator,
    wire_proto as proto,
};
use rusqlite::{Connection, OptionalExtension, params};

use sha2::{Digest, Sha256};

use super::fact::{Content, FactId, HistoryFact, MediaFact, MessageFact, MessageRef};
use super::store::MediaId;
use super::{History, HistoryError, HistoryOrigin};
use crate::attachment::{Attachment, PartialFile};

/// The pointer format needs a relay. Nothing connects to this one: the
/// `invalid` domain never resolves.
const NO_RELAY: &str = "wss://history.invalid/ws";

impl History {
    /// Keeps a copy of attachment `index` of a message, read from `source`,
    /// for as long as history keeps the message. Keeping one again does
    /// nothing. A host calls it after it fetched or sent the attachment.
    pub fn keep_attachment(
        &mut self,
        message: &MessageRef,
        index: usize,
        source: &mut impl Read,
    ) -> Result<(), HistoryError> {
        let held = self.rows().message(message.fact_id())?;
        let Some(original) = held.and_then(|held| attachment(&held, index).cloned()) else {
            return Err(HistoryError::NotHeld);
        };
        let index = index as u32;
        if self.copy_of(message, index)?.is_some() {
            return Ok(());
        }
        let sealer = AttachmentSealer::new(original.size()).map_err(|_| HistoryError::TooLarge)?;
        self.change(|merge| {
            let mut locators = Vec::with_capacity(sealer.chunk_count());
            let mut left = original.size();
            for chunk in 0..sealer.chunk_count() {
                let length = left.min(CHUNK_BYTES as u64);
                left -= length;
                let mut plaintext = zeroize::Zeroizing::new(vec![0; length as usize]);
                source.read_exact(&mut plaintext)?;
                let (locator, sealed) = sealer
                    .seal(chunk, &plaintext)
                    .map_err(|_| HistoryError::TooLarge)?;
                put_chunk(merge.rows.db, &locator, &sealed, true)?;
                locators.push(locator.to_vec());
            }
            let copy = AttachmentPointer::from_proto(&proto::AttachmentPointer {
                relay_url: NO_RELAY.into(),
                chunk_locators: locators,
                key: sealer.key().to_vec(),
                size: original.size(),
                media_type: original.media_type().into(),
                ..Default::default()
            })
            .map_err(|_| HistoryError::TooLarge)?;
            merge.apply(
                HistoryFact::Media(MediaFact {
                    target: message.clone(),
                    index,
                    copy: Attachment::of(copy),
                    original: Some(digest(&original)),
                }),
                HistoryOrigin::ThisDevice,
            )
        })?;
        Ok(())
    }

    /// Writes history's copy of an attachment to `sink`. On an error the sink
    /// holds a prefix that must be discarded. [`HistoryError::MediaMissing`]
    /// means that no copy was kept, or that part of it is not on this device:
    /// [`fetch_history_attachment`](crate::client::fetch_history_attachment)
    /// brings it from the store.
    pub fn open_attachment(
        &self,
        message: &MessageRef,
        index: usize,
        sink: &mut impl Write,
    ) -> Result<(), HistoryError> {
        let copy = self
            .copy_of(message, index as u32)?
            .ok_or(HistoryError::MediaMissing)?;
        let opener = AttachmentOpener::new(copy.pointer());
        for (chunk, locator) in copy.pointer().chunk_locators().iter().enumerate() {
            let sealed = self.chunk(locator)?.ok_or(HistoryError::MediaMissing)?;
            let plaintext = opener
                .open(chunk, &sealed)
                .map_err(|_| HistoryError::Corrupt("an attachment's copy"))?;
            sink.write_all(&plaintext)?;
        }
        Ok(())
    }

    /// [`History::open_attachment`] into the file at `path`, replacing one
    /// there. `path` is complete or untouched.
    pub fn write_attachment(
        &self,
        message: &MessageRef,
        index: usize,
        path: &Path,
    ) -> Result<(), HistoryError> {
        let mut partial = PartialFile::beside(path)?;
        self.open_attachment(message, index, partial.file())?;
        Ok(partial.finish()?)
    }

    /// The chunks of a kept attachment that this device does not hold.
    pub(crate) fn missing_media(
        &self,
        message: &MessageRef,
        index: usize,
    ) -> Result<Vec<MediaId>, HistoryError> {
        let copy = self
            .copy_of(message, index as u32)?
            .ok_or(HistoryError::MediaMissing)?;
        let mut missing = Vec::new();
        for locator in copy.pointer().chunk_locators() {
            if self.chunk(locator)?.is_none() {
                missing.push(*locator);
            }
        }
        Ok(missing)
    }

    /// Keeps a chunk the store gave back, if it is the one that was asked for.
    pub(super) fn keep_media(&self, id: &MediaId, sealed: &[u8]) -> Result<(), HistoryError> {
        if blob_locator(sealed) != *id {
            return Err(HistoryError::Corrupt("an attachment's copy in the store"));
        }
        put_chunk(&self.db, id, sealed, false)
    }

    fn copy_of(
        &self,
        message: &MessageRef,
        index: u32,
    ) -> Result<Option<Attachment>, HistoryError> {
        let rows = self.rows();
        let held = rows.get(FactId::media_of(message.fact_id(), index))?;
        let Some(HistoryFact::Media(media)) = held.map(|held| held.fact) else {
            return Ok(None);
        };
        let message = rows.message(message.fact_id())?;
        let is_of_message = message.is_none_or(|message| is_copy_of(&media, &message));
        Ok(is_of_message.then_some(media.copy))
    }

    fn chunk(&self, id: &MediaId) -> Result<Option<Vec<u8>>, HistoryError> {
        Ok(self
            .db
            .prepare_cached("SELECT bytes FROM media WHERE locator = ?1")?
            .query_row([id], |row| row.get(0))
            .optional()?)
    }

    /// A chunk the store still needs.
    pub(super) fn media_outbox(&self) -> Result<Option<(MediaId, Vec<u8>)>, HistoryError> {
        Ok(self
            .db
            .prepare_cached("SELECT locator, bytes FROM media WHERE outbox = 1 LIMIT 1")?
            .query_row([], |row| Ok((row.get(0)?, row.get(1)?)))
            .optional()?)
    }

    pub(super) fn media_sent(&self, id: &MediaId) -> Result<(), HistoryError> {
        self.db
            .prepare_cached("UPDATE media SET outbox = 0 WHERE locator = ?1")?
            .execute([id])?;
        Ok(())
    }
}

fn attachment(message: &MessageFact, index: usize) -> Option<&Attachment> {
    match &message.content {
        Content::Text { attachments, .. } => attachments.get(index),
        _ => None,
    }
}

fn digest(attachment: &Attachment) -> [u8; 32] {
    Sha256::digest(attachment.to_bytes()).into()
}

/// Whether two kept copies share their chunks.
pub(super) fn is_same_copy(a: &HistoryFact, b: &HistoryFact) -> bool {
    match (a, b) {
        (HistoryFact::Media(a), HistoryFact::Media(b)) => a.copy == b.copy,
        _ => true,
    }
}

/// Whether `media` can be a copy of an attachment of `message`. One that does not
/// say what it was made of can.
pub(super) fn is_copy_of(media: &MediaFact, message: &MessageFact) -> bool {
    media.original.is_none_or(|original| {
        let attachment = attachment(message, media.index as usize);
        attachment.is_some_and(|attachment| digest(attachment) == original)
    })
}

fn put_chunk(
    db: &Connection,
    id: &MediaId,
    sealed: &[u8],
    outbox: bool,
) -> Result<(), HistoryError> {
    db.prepare_cached("INSERT OR IGNORE INTO media (locator, outbox, bytes) VALUES (?1, ?2, ?3)")?
        .execute(params![id, outbox, sealed])?;
    Ok(())
}

// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! History's own copies of attachments. A copy is sealed again under a fresh
//! key, so its chunks share no bytes with the relay's, and it is still there
//! after the relay's 30 days.

use std::io::{Read, Write};

use pigeon_core::{
    wire_proto as proto, AttachmentOpener, AttachmentPointer, AttachmentSealer, CHUNK_BYTES,
};
use rusqlite::{params, Connection, OptionalExtension};

use super::fact::{Content, FactId, HistoryFact, MediaFact, MessageRef};
use super::store::{HistoryStore, MediaId};
use super::{History, HistoryError, HistoryOrigin};
use crate::attachment::Attachment;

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
        let Some(original) = self.attachment_of(message, index)? else {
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
                }),
                HistoryOrigin::ThisDevice,
            )
        })?;
        Ok(())
    }

    /// Writes history's copy of an attachment to `sink`, taking chunks this
    /// device does not have from `store` and keeping them. On an error the
    /// sink holds a prefix that must be discarded.
    /// [`HistoryError::MediaMissing`] means no copy was kept, or the store
    /// does not have it now.
    pub fn open_attachment(
        &self,
        message: &MessageRef,
        index: usize,
        store: Option<&dyn HistoryStore>,
        sink: &mut impl Write,
    ) -> Result<(), HistoryError> {
        let copy = self
            .copy_of(message, index as u32)?
            .ok_or(HistoryError::MediaMissing)?;
        let opener = AttachmentOpener::new(copy.pointer());
        for (chunk, locator) in copy.pointer().chunk_locators().iter().enumerate() {
            let (sealed, fetched) = match self.chunk(locator)? {
                Some(sealed) => (sealed, false),
                None => {
                    let fetched = match store {
                        Some(store) => store.media(locator)?,
                        None => None,
                    };
                    (fetched.ok_or(HistoryError::MediaMissing)?, true)
                }
            };
            let plaintext = opener
                .open(chunk, &sealed)
                .map_err(|_| HistoryError::Corrupt("an attachment's copy"))?;
            if fetched {
                put_chunk(&self.db, locator, &sealed, false)?;
            }
            sink.write_all(&plaintext)?;
        }
        Ok(())
    }

    fn attachment_of(
        &self,
        message: &MessageRef,
        index: usize,
    ) -> Result<Option<Attachment>, HistoryError> {
        let held = self.rows().get(message.fact_id())?;
        Ok(held.and_then(|held| match held.fact {
            HistoryFact::Message(message) => match message.content {
                Content::Text { attachments, .. } => attachments.into_iter().nth(index),
                _ => None,
            },
            _ => None,
        }))
    }

    fn copy_of(
        &self,
        message: &MessageRef,
        index: u32,
    ) -> Result<Option<Attachment>, HistoryError> {
        let held = self
            .rows()
            .get(FactId::media_of(message.fact_id(), index))?;
        Ok(held.and_then(|held| match held.fact {
            HistoryFact::Media(media) => Some(media.copy),
            _ => None,
        }))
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

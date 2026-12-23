// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Upload and fetch against in-memory relays that follow blob protocol 1's
//! rules, so no test touches a network.

use std::collections::{HashMap, VecDeque};
use std::io::{Cursor, Read, Seek, SeekFrom};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use pigeon_core::{blob_locator, BlobPutAuthorization, Signature, CHUNK_BYTES, SIGNATURE_BYTES};

use super::link::{Answer, Connector, Link, Request};
use super::transfer::{fetch, upload, Progress, Scope};
use super::wire::{Locator, Refusal};
use super::{Attachment, AttachmentError, AttachmentMetadata};

const A: &str = "wss://a.example/ws";
const B: &str = "wss://b.example/ws";
const RECIPIENT: [u8; 32] = [0xcd; 32];

#[derive(Default)]
pub(crate) struct Relay {
    pub(crate) blobs: HashMap<Locator, Vec<u8>>,
    /// Blobs it takes before answering `at_capacity`.
    room: Option<usize>,
    pub(crate) offline: bool,
    /// Puts it answers before the connection drops.
    drops_after: Option<usize>,
    puts: usize,
    readers: Vec<u32>,
}

#[derive(Clone, Default)]
pub(crate) struct Relays(Arc<Mutex<HashMap<String, Relay>>>);

impl Relays {
    pub(crate) fn with(self, url: &str, relay: Relay) -> Self {
        self.0.lock().unwrap().insert(url.into(), relay);
        self
    }

    pub(crate) fn relay<T>(&self, url: &str, read: impl FnOnce(&mut Relay) -> T) -> T {
        read(self.0.lock().unwrap().get_mut(url).unwrap())
    }
}

pub(crate) struct FakeLink {
    relays: Relays,
    url: String,
    answers: VecDeque<Result<Answer, String>>,
}

impl Connector for Relays {
    type Link = FakeLink;

    async fn connect(&self, relay_url: &str) -> Result<FakeLink, String> {
        if self.relay(relay_url, |relay| relay.offline) {
            return Err("connection refused".into());
        }
        Ok(FakeLink {
            relays: self.clone(),
            url: relay_url.into(),
            answers: VecDeque::new(),
        })
    }
}

impl Link for FakeLink {
    async fn send(&mut self, request: Request<'_>) -> Result<(), String> {
        let answer = self.relays.relay(&self.url, |relay| match request {
            Request::PutMailbox { locator, blob, .. } => relay.put(locator, blob, 1),
            Request::PutGroup {
                locator,
                blob,
                readers,
                ..
            } => relay.put(locator, blob, readers),
            Request::Get { locator } => Ok(match relay.blobs.get(&locator) {
                Some(blob) => Answer::Blob(locator, blob.clone()),
                None => Answer::Missing(locator),
            }),
        });
        self.answers.push_back(answer);
        Ok(())
    }

    async fn answer(&mut self) -> Result<Answer, String> {
        self.answers.pop_front().expect("a reply per request")
    }
}

impl Relay {
    fn put(&mut self, locator: Locator, blob: &[u8], readers: u32) -> Result<Answer, String> {
        if self.drops_after == Some(self.puts) {
            return Err("connection reset".into());
        }
        self.puts += 1;
        self.readers.push(readers);
        if blob_locator(blob) != locator {
            return Ok(Answer::Refused(Some(locator), Refusal::Rejected));
        }
        if !self.blobs.contains_key(&locator) && self.room == Some(self.blobs.len()) {
            return Ok(Answer::Refused(Some(locator), Refusal::AtCapacity));
        }
        self.blobs.insert(locator, blob.to_vec());
        Ok(Answer::Stored(locator))
    }
}

fn photo() -> AttachmentMetadata {
    AttachmentMetadata {
        media_type: "image/jpeg".into(),
        file_name: Some("beach.jpg".into()),
        width: 4032,
        height: 3024,
        thumbnail: vec![0xff, 0xd8, 0xff],
        ..AttachmentMetadata::default()
    }
}

fn bytes(size: usize) -> Vec<u8> {
    (0..size).map(|index| (index % 251) as u8).collect()
}

fn mailbox() -> Scope {
    Scope::Mailbox {
        recipient: RECIPIENT,
    }
}

fn relays(urls: &[&str]) -> Vec<String> {
    urls.iter().map(|url| url.to_string()).collect()
}

async fn upload_bytes(
    connector: &Relays,
    to: &[&str],
    scope: &Scope,
    plaintext: &[u8],
) -> Result<Attachment, AttachmentError> {
    let mut source = Cursor::new(plaintext.to_vec());
    upload(
        connector,
        &relays(to),
        scope,
        &mut source,
        &photo(),
        &Progress::default(),
    )
    .await
}

async fn fetch_bytes(
    connector: &Relays,
    attachment: &Attachment,
) -> Result<Vec<u8>, AttachmentError> {
    let mut sink = Vec::new();
    fetch(
        connector,
        attachment.pointer(),
        &mut sink,
        &Progress::default(),
    )
    .await?;
    Ok(sink)
}

#[tokio::test]
async fn an_uploaded_attachment_fetches_back_byte_for_byte() {
    for size in [0, 1, 5_000, CHUNK_BYTES, 2 * CHUNK_BYTES + 300_000] {
        let connector = Relays::default().with(A, Relay::default());
        let plaintext = bytes(size);
        let attachment = upload_bytes(&connector, &[A], &mailbox(), &plaintext)
            .await
            .unwrap();
        assert_eq!(attachment.size(), size as u64);
        assert_eq!(attachment.media_type(), "image/jpeg");
        assert_eq!(attachment.file_name(), Some("beach.jpg"));
        assert_eq!(attachment.pointer().relay_url(), A);
        assert_eq!(
            connector.relay(A, |relay| relay.blobs.len()),
            size.div_ceil(CHUNK_BYTES).max(1)
        );
        assert_eq!(
            fetch_bytes(&connector, &attachment).await.unwrap(),
            plaintext
        );
    }
}

#[tokio::test]
async fn a_full_relay_hands_the_upload_to_the_next_card_relay() {
    let connector = Relays::default()
        .with(
            A,
            Relay {
                room: Some(1),
                ..Relay::default()
            },
        )
        .with(B, Relay::default());
    let plaintext = bytes(2 * CHUNK_BYTES + 1);
    let attachment = upload_bytes(&connector, &[A, B], &mailbox(), &plaintext)
        .await
        .unwrap();
    assert_eq!(attachment.pointer().relay_url(), B);
    assert_eq!(
        fetch_bytes(&connector, &attachment).await.unwrap(),
        plaintext
    );
}

#[tokio::test]
async fn a_dropped_upload_is_stored_whole_on_the_next_relay() {
    let connector = Relays::default()
        .with(
            A,
            Relay {
                drops_after: Some(1),
                ..Relay::default()
            },
        )
        .with(
            B,
            Relay {
                offline: true,
                ..Relay::default()
            },
        );
    let plaintext = bytes(CHUNK_BYTES + 10);
    let error = upload_bytes(&connector, &[A, B], &mailbox(), &plaintext)
        .await
        .unwrap_err();
    assert!(matches!(error, AttachmentError::Offline(_)), "{error:?}");

    // The host retries once A is back: the chunk A already holds is stored
    // again under its locator and charged once.
    connector.relay(A, |relay| relay.drops_after = None);
    let attachment = upload_bytes(&connector, &[A, B], &mailbox(), &plaintext)
        .await
        .unwrap();
    assert_eq!(attachment.pointer().relay_url(), A);
    assert_eq!(
        fetch_bytes(&connector, &attachment).await.unwrap(),
        plaintext
    );
}

#[tokio::test]
async fn every_relay_refusing_returns_the_last_refusal() {
    let full = || Relay {
        room: Some(0),
        ..Relay::default()
    };
    let connector = Relays::default().with(A, full()).with(B, full());
    let error = upload_bytes(&connector, &[A, B], &mailbox(), &bytes(10))
        .await
        .unwrap_err();
    assert!(
        matches!(error, AttachmentError::Refused(Refusal::AtCapacity)),
        "{error:?}"
    );
}

#[tokio::test]
async fn a_contact_with_no_relay_cannot_be_sent_an_attachment() {
    let error = upload_bytes(&Relays::default(), &[], &mailbox(), &bytes(10))
        .await
        .unwrap_err();
    assert!(matches!(error, AttachmentError::NoRelay), "{error:?}");
}

#[tokio::test]
async fn a_group_upload_signs_every_chunk_for_the_other_members() {
    let connector = Relays::default().with(A, Relay::default());
    let signed = Arc::new(AtomicUsize::new(0));
    let counter = signed.clone();
    let scope = Scope::Group {
        readers: 2,
        authorize: Box::new(move |_| {
            counter.fetch_add(1, Ordering::SeqCst);
            Ok(BlobPutAuthorization {
                coordination_id: [1; 32],
                capability_id: [2; 32],
                signature: Signature::from_bytes(&[3; SIGNATURE_BYTES]).unwrap(),
            })
        }),
    };
    let plaintext = bytes(3 * CHUNK_BYTES);
    let attachment = upload_bytes(&connector, &[A], &scope, &plaintext)
        .await
        .unwrap();
    assert_eq!(signed.load(Ordering::SeqCst), 3);
    assert_eq!(connector.relay(A, |relay| relay.readers.clone()), [2, 2, 2]);
    assert_eq!(
        fetch_bytes(&connector, &attachment).await.unwrap(),
        plaintext
    );
}

#[tokio::test]
async fn metadata_a_pointer_cannot_carry_uploads_nothing() {
    let connector = Relays::default().with(A, Relay::default());
    for metadata in [
        AttachmentMetadata::default(),
        AttachmentMetadata {
            file_name: Some("../etc/passwd".into()),
            ..photo()
        },
        AttachmentMetadata {
            thumbnail: vec![0; pigeon_core::MAX_THUMBNAIL_BYTES + 1],
            ..photo()
        },
    ] {
        let mut source = Cursor::new(bytes(10));
        let error = upload(
            &connector,
            &relays(&[A]),
            &mailbox(),
            &mut source,
            &metadata,
            &Progress::default(),
        )
        .await
        .unwrap_err();
        assert!(matches!(error, AttachmentError::Invalid), "{error:?}");
    }
    assert_eq!(connector.relay(A, |relay| relay.puts), 0);
}

/// A source that is all zeros and reports any size, so the size limit is
/// tested without 100 MiB of memory.
struct Zeros(u64, u64);

impl Read for Zeros {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        buffer.fill(0);
        Ok(buffer.len())
    }
}

impl Seek for Zeros {
    fn seek(&mut self, position: SeekFrom) -> std::io::Result<u64> {
        self.1 = match position {
            SeekFrom::End(_) => self.0,
            _ => 0,
        };
        Ok(self.1)
    }
}

#[tokio::test]
async fn an_attachment_over_100_mib_is_refused_before_uploading() {
    let connector = Relays::default().with(A, Relay::default());
    let mut source = Zeros(pigeon_core::MAX_ATTACHMENT_BYTES + 1, 0);
    let error = upload(
        &connector,
        &relays(&[A]),
        &mailbox(),
        &mut source,
        &photo(),
        &Progress::default(),
    )
    .await
    .unwrap_err();
    assert!(matches!(error, AttachmentError::TooLarge), "{error:?}");
    assert_eq!(connector.relay(A, |relay| relay.puts), 0);
}

#[tokio::test]
async fn an_expired_attachment_is_no_longer_available() {
    let connector = Relays::default().with(A, Relay::default());
    let attachment = upload_bytes(&connector, &[A], &mailbox(), &bytes(10))
        .await
        .unwrap();
    connector.relay(A, |relay| relay.blobs.clear());
    let error = fetch_bytes(&connector, &attachment).await.unwrap_err();
    assert!(matches!(error, AttachmentError::Missing), "{error:?}");
}

#[tokio::test]
async fn a_blob_that_does_not_match_its_pointer_is_refused() {
    let connector = Relays::default().with(A, Relay::default());
    let attachment = upload_bytes(&connector, &[A], &mailbox(), &bytes(10))
        .await
        .unwrap();
    connector.relay(A, |relay| {
        for blob in relay.blobs.values_mut() {
            blob[0] ^= 1;
        }
    });
    let error = fetch_bytes(&connector, &attachment).await.unwrap_err();
    assert!(matches!(error, AttachmentError::Corrupt), "{error:?}");
}

#[test]
fn an_attachment_survives_a_hosts_history() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let connector = Relays::default().with(A, Relay::default());
    let attachment = runtime
        .block_on(upload_bytes(&connector, &[A], &mailbox(), &bytes(10)))
        .unwrap();
    assert_eq!(
        Attachment::from_bytes(&attachment.to_bytes()).unwrap(),
        attachment
    );
    assert!(matches!(
        Attachment::from_bytes(b"not a pointer"),
        Err(AttachmentError::Invalid)
    ));
    let logged = format!("{attachment:?}");
    assert!(
        !logged.contains("beach") && !logged.contains("a.example"),
        "{logged}"
    );
}

/// Compiles only if a host can spawn uploads and fetches on a multi-threaded
/// runtime.
#[allow(dead_code)]
fn transfers_can_run_on_a_spawned_task(
    attachments: &super::Attachments,
    contact: &crate::directory::Contact,
    attachment: &Attachment,
) {
    fn spawnable<T: Send>(_: T) {}
    let mut source = Cursor::new(Vec::new());
    let mut sink = Vec::new();
    let metadata = AttachmentMetadata::default();
    spawnable(attachments.upload_to_contact(contact, &mut source, &metadata));
    spawnable(attachments.upload_to_group("00", &mut source, &metadata));
    spawnable(attachments.fetch(attachment, &mut sink));
}

#[tokio::test]
async fn a_transfer_reports_every_chunk_and_starts_over_on_another_relay() {
    let full = Relay {
        room: Some(1),
        ..Relay::default()
    };
    let connector = Relays::default().with(A, full).with(B, Relay::default());
    let reports: Arc<Mutex<Vec<(u64, u64)>>> = Arc::default();
    let sink = reports.clone();
    let progress = Progress(Some(Arc::new(move |moved, total| {
        sink.lock().unwrap().push((moved, total));
    })));
    let (chunk, size) = (CHUNK_BYTES as u64, CHUNK_BYTES as u64 + 7);
    let mut source = Cursor::new(bytes(size as usize));
    let stored = upload(
        &connector,
        &relays(&[A, B]),
        &mailbox(),
        &mut source,
        &photo(),
        &progress,
    )
    .await
    .unwrap();
    let whole = [(0, size), (chunk, size), (size, size)];
    assert_eq!(
        std::mem::take(&mut *reports.lock().unwrap()),
        [&whole[..2], &whole].concat()
    );
    fetch(&connector, stored.pointer(), &mut Vec::new(), &progress)
        .await
        .unwrap();
    assert_eq!(*reports.lock().unwrap(), whole);
}

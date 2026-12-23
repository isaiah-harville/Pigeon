// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Photos, videos, and files (`docs/design/attachments.md`). An attachment
//! is sealed a chunk at a time and uploaded as blobs over `/blob/ws` (blob
//! protocol 1) before the message that points at it is sent: to the
//! recipient's card relays for a 1:1 chat, or to the group relay. A receiver
//! fetches the blobs by locator, verifies them, and opens them.
//!
//! The flow for a host:
//!
//! 1. [`Attachments::upload_to_contact`] or [`Attachments::upload_to_group`]
//!    returns an [`Attachment`] once every chunk is stored.
//! 2. [`Client::send_message`] or [`Client::send_group_message`] sends it
//!    with the text, through the normal outbox.
//! 3. The receiver's `Message` or `GroupMessage` event lists it, and
//!    [`Attachments::fetch`] writes its plaintext to a sink.
//!
//! [`Client::send_message`]: crate::client::Client::send_message
//! [`Client::send_group_message`]: crate::client::Client::send_group_message

use std::fs::File;
use std::io::{Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use pigeon_core::{AttachmentPointer, GroupId, wire_proto as proto};
use prost::Message as _;
use rustls::ClientConfig;

use crate::client::{Client, ClientError, Recipient, new_uuid};

pub(crate) mod link;
pub(crate) mod transfer;
pub mod wire;

#[cfg(test)]
pub(crate) mod tests;
#[cfg(test)]
mod wire_corpus_tests;

pub use wire::Refusal;

use link::TlsConnector;
use transfer::{Progress, Scope};

/// An attachment a message carries: what a host shows, and what
/// [`Attachments::fetch`] needs to get its bytes. The name, type,
/// dimensions, and thumbnail are the sender's claims. The key that opens the
/// blobs is inside, so a host that keeps one keeps it sealed at rest.
#[derive(Clone, PartialEq, Eq)]
pub struct Attachment(AttachmentPointer);

impl Attachment {
    /// The MIME type, such as `image/jpeg`.
    pub fn media_type(&self) -> &str {
        self.0.media_type()
    }

    /// The file name, never a path. A host never uses it as one.
    pub fn file_name(&self) -> Option<&str> {
        self.0.file_name()
    }

    /// Plaintext bytes.
    pub fn size(&self) -> u64 {
        self.0.size()
    }

    /// Pixels, 0 when not an image or video.
    pub fn width(&self) -> u32 {
        self.0.width()
    }

    pub fn height(&self) -> u32 {
        self.0.height()
    }

    /// 0 when not a video or audio clip.
    pub fn duration_ms(&self) -> u32 {
        self.0.duration_ms()
    }

    /// A JPEG of at most 16 KiB, or empty.
    pub fn thumbnail(&self) -> &[u8] {
        self.0.thumbnail()
    }

    /// The encoded pointer, for a host's own history.
    pub fn to_bytes(&self) -> Vec<u8> {
        self.0.to_proto().encode_to_vec()
    }

    /// Reads back [`Attachment::to_bytes`], checking every pointer rule.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, AttachmentError> {
        proto::AttachmentPointer::decode(bytes)
            .ok()
            .and_then(|pointer| AttachmentPointer::from_proto(&pointer).ok())
            .map(Self)
            .ok_or(AttachmentError::Invalid)
    }

    pub(crate) fn of(pointer: AttachmentPointer) -> Self {
        Self(pointer)
    }

    pub(crate) fn pointer(&self) -> &AttachmentPointer {
        &self.0
    }
}

/// Only the type and size: the name, key, and locators stay out of logs.
impl std::fmt::Debug for Attachment {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Attachment")
            .field("media_type", &self.media_type())
            .field("size", &self.size())
            .finish_non_exhaustive()
    }
}

/// What the sender says about an attachment it uploads.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AttachmentMetadata {
    /// 1 to 127 bytes of printable ASCII with one `/`, such as `image/jpeg`.
    pub media_type: String,
    /// At most 255 bytes, with no `/`, `\`, or control characters.
    pub file_name: Option<String>,
    pub width: u32,
    pub height: u32,
    pub duration_ms: u32,
    /// A JPEG of at most 16 KiB, or empty.
    pub thumbnail: Vec<u8>,
}

#[derive(Debug)]
pub enum AttachmentError {
    /// The metadata or relay URL breaks a pointer rule: an empty or
    /// malformed media type, a file name with a path separator, or a
    /// thumbnail over 16 KiB.
    Invalid,
    /// The attachment is over 100 MiB.
    TooLarge,
    /// The contact's card names no relay, or their chat has not opened.
    NoRelay,
    Client(ClientError),
    /// The attachment is on this host, which is not a relay of this user, of
    /// their other devices, or of their groups. Fetching it would show that server
    /// this user's network address.
    UnknownRelay(String),
    /// A relay refused a blob. Every relay tried refused, for a contact.
    Refused(Refusal),
    /// No relay could be reached, or one broke the protocol. Try again later.
    Offline(String),
    /// The relay no longer has the attachment: it expired, or its fetches
    /// are used up. A host shows it as no longer available.
    Missing,
    /// A blob did not match its pointer. Nothing it opened is usable.
    Corrupt,
    /// Reading the source or writing the sink failed.
    Io(std::io::Error),
}

impl std::fmt::Display for AttachmentError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Invalid => f.write_str(
                "the attachment's type, name, or thumbnail is not allowed: the type needs one `/`, \
                 the name has no path separators, and the thumbnail is at most 16 KiB",
            ),
            Self::TooLarge => f.write_str("attachments are limited to 100 MiB"),
            Self::NoRelay => {
                f.write_str("this contact has no relay to upload to yet; send them a message first")
            }
            Self::Client(error) => write!(f, "{error}"),
            Self::UnknownRelay(host) => write!(
                f,
                "this attachment is on {host}, which is not one of your relays, so fetching it \
                 would show that server your network address; ask the sender to send it again"
            ),
            Self::Refused(reason) => write!(f, "the relay {reason}"),
            Self::Offline(error) => write!(f, "could not reach the relay: {error}"),
            Self::Missing => f.write_str("this attachment is no longer available"),
            Self::Corrupt => f.write_str("the attachment does not match its message"),
            Self::Io(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for AttachmentError {}

impl From<ClientError> for AttachmentError {
    fn from(error: ClientError) -> Self {
        Self::Client(error)
    }
}

impl From<std::io::Error> for AttachmentError {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}

/// Uploads and fetches attachments over short-lived relay sockets. The
/// client is locked only between network steps.
#[derive(Clone)]
pub struct Attachments {
    client: Arc<Mutex<Client>>,
    relays: Arc<TlsConnector>,
    progress: Progress,
}

impl Attachments {
    /// `tls` comes from [`crate::tls::client_config`].
    pub fn new(client: Arc<Mutex<Client>>, tls: Arc<ClientConfig>) -> Self {
        Self {
            client,
            relays: Arc::new(TlsConnector { tls }),
            progress: Progress::default(),
        }
    }

    /// Tells `report` how many plaintext bytes of how many are done, at the
    /// start and after each chunk of up to 1 MiB. The count starts over when an
    /// upload moves on to another relay. To cancel a transfer, drop its future.
    pub fn reporting(self, report: impl Fn(u64, u64) + Send + Sync + 'static) -> Self {
        Self {
            progress: Progress(Some(Arc::new(report))),
            ..self
        }
    }

    /// Seals `source` and stores it for a contact, or for every device of a
    /// person, on the first of their card relays that stores every chunk.
    /// `source` is read from its start, once per relay tried, a chunk at a time.
    pub async fn upload_to_contact(
        &self,
        to: &impl Recipient,
        source: &mut (impl Read + Seek + Send),
        metadata: &AttachmentMetadata,
    ) -> Result<Attachment, AttachmentError> {
        let (recipient, relays) = self.client.lock().unwrap().blob_route(to)?;
        let scope = Scope::Mailbox { recipient };
        transfer::upload(
            &*self.relays,
            &relays,
            &scope,
            source,
            metadata,
            &self.progress,
        )
        .await
    }

    /// Seals `source` and stores it on the group's relay for every other
    /// member to read. Each chunk is signed with this member's group
    /// capability.
    pub async fn upload_to_group(
        &self,
        group_id: &str,
        source: &mut (impl Read + Seek + Send),
        metadata: &AttachmentMetadata,
    ) -> Result<Attachment, AttachmentError> {
        let route = self.client.lock().unwrap().group_blob_route(group_id)?;
        let client = self.client.clone();
        let (id, readers) = (GroupId::from_bytes(route.group_id), route.readers);
        let scope = Scope::Group {
            readers,
            authorize: Box::new(move |locator| {
                Ok(client
                    .lock()
                    .unwrap()
                    .sign_group_blob_put(id, *locator, readers)?)
            }),
        };
        transfer::upload(
            &*self.relays,
            &[route.relay_url],
            &scope,
            source,
            metadata,
            &self.progress,
        )
        .await
    }

    /// Fetches, verifies, and opens `attachment`, writing its plaintext to
    /// `sink` a chunk at a time. On an error the sink holds a prefix that
    /// must be discarded: write to a temporary file and keep it only on
    /// `Ok`. Each fetch spends one of the relay's limited reads.
    ///
    /// Only relays that this user's devices and groups use are contacted,
    /// current ones and ones left in the last 60 days: an attachment on any other
    /// relay is [`AttachmentError::UnknownRelay`].
    pub async fn fetch(
        &self,
        attachment: &Attachment,
        sink: &mut (impl Write + Send),
    ) -> Result<(), AttachmentError> {
        self.client
            .lock()
            .unwrap()
            .check_blob_relay(attachment.pointer().relay_url())?;
        transfer::fetch(&*self.relays, attachment.pointer(), sink, &self.progress).await
    }

    /// [`Attachments::fetch`] into the file at `path`, replacing one there.
    /// It appears complete and synced to disk, or not at all.
    pub async fn fetch_to_file(
        &self,
        attachment: &Attachment,
        path: &Path,
    ) -> Result<(), AttachmentError> {
        let mut partial = PartialFile::beside(path)?;
        self.fetch(attachment, partial.file()).await?;
        Ok(partial.finish()?)
    }
}

/// A file being written beside the place it is for, and removed unless it was
/// finished.
pub(crate) struct PartialFile<'a> {
    file: File,
    part: PathBuf,
    path: &'a Path,
}

impl<'a> PartialFile<'a> {
    pub(crate) fn beside(path: &'a Path) -> std::io::Result<Self> {
        let mut name = path.as_os_str().to_owned();
        name.push(format!(".{}.part", new_uuid()));
        let part = PathBuf::from(name);
        Ok(Self {
            file: File::create_new(&part)?,
            part,
            path,
        })
    }

    pub(crate) fn file(&mut self) -> &mut File {
        &mut self.file
    }

    pub(crate) fn finish(self) -> std::io::Result<()> {
        self.file.sync_all()?;
        std::fs::rename(&self.part, self.path)
    }
}

impl Drop for PartialFile<'_> {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.part);
    }
}

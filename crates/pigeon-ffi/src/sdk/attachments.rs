// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Attachments by file path: upload one, send the message that carries it,
//! and fetch a received one. Transfers run whether or not the client is
//! started, and `close` ends them.

use std::fs::File;
use std::future::Future;
use std::path::PathBuf;
use std::sync::Arc;

use pigeon_client::attachment::{self, AttachmentError, Attachments};

use super::transfer::EndsWith;
use super::{recipient, AttachmentTransfer, MessagingClient, MessagingError};

/// A photo, video, or file on a relay. The name, type, dimensions, and
/// thumbnail are the sender's claims. Never use the name as a path.
#[derive(uniffi::Record, Clone, PartialEq, Eq)]
pub struct Attachment {
    pub media_type: String,
    pub file_name: Option<String>,
    /// Bytes.
    pub size: u64,
    /// Pixels, 0 when not an image or video.
    pub width: u32,
    pub height: u32,
    /// 0 when not a video or audio clip.
    pub duration_ms: u32,
    /// A JPEG of at most 16 KiB, or empty.
    pub thumbnail: Vec<u8>,
    /// Where the file is and the key that opens it, for `fetch_attachment`.
    /// Whoever has it can read the file: keep it sealed at rest, and out of
    /// logs.
    pub pointer: Vec<u8>,
}

/// Only the type and size, as in `pigeon-client`: the pointer opens the file.
impl std::fmt::Debug for Attachment {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Attachment")
            .field("media_type", &self.media_type)
            .field("size", &self.size)
            .finish_non_exhaustive()
    }
}

impl From<attachment::Attachment> for Attachment {
    fn from(attachment: attachment::Attachment) -> Self {
        Self {
            media_type: attachment.media_type().to_owned(),
            file_name: attachment.file_name().map(str::to_owned),
            size: attachment.size(),
            width: attachment.width(),
            height: attachment.height(),
            duration_ms: attachment.duration_ms(),
            thumbnail: attachment.thumbnail().to_vec(),
            pointer: attachment.to_bytes(),
        }
    }
}

impl Attachment {
    pub(super) fn pointer(&self) -> Result<attachment::Attachment, MessagingError> {
        Ok(attachment::Attachment::from_bytes(&self.pointer)?)
    }
}

/// What the sender says about a file it uploads.
#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct AttachmentMetadata {
    /// The MIME type, such as `image/jpeg`.
    pub media_type: String,
    #[uniffi(default = None)]
    pub file_name: Option<String>,
    #[uniffi(default = 0)]
    pub width: u32,
    #[uniffi(default = 0)]
    pub height: u32,
    #[uniffi(default = 0)]
    pub duration_ms: u32,
    /// A JPEG of at most 16 KiB.
    #[uniffi(default = None)]
    pub thumbnail: Option<Vec<u8>>,
}

impl From<AttachmentMetadata> for attachment::AttachmentMetadata {
    fn from(metadata: AttachmentMetadata) -> Self {
        Self {
            media_type: metadata.media_type,
            file_name: metadata.file_name,
            width: metadata.width,
            height: metadata.height,
            duration_ms: metadata.duration_ms,
            thumbnail: metadata.thumbnail.unwrap_or_default(),
        }
    }
}

#[uniffi::export]
impl MessagingClient {
    /// Encrypts the file at `path` and stores it on the first of the
    /// contact's relays that takes it. `member_id` is their member id or a
    /// person id. Send it with `send_message`.
    /// `transfer` shows the progress and can cancel it.
    #[uniffi::method(default(transfer = None))]
    pub async fn upload_attachment(
        &self,
        member_id: String,
        path: String,
        metadata: AttachmentMetadata,
        transfer: Option<Arc<AttachmentTransfer>>,
    ) -> Result<Attachment, MessagingError> {
        let _ended = transfer.clone().map(EndsWith);
        let to = recipient(&member_id)?;
        self.transfer(transfer, |attachments| async move {
            let mut file = File::open(path)?;
            let stored = attachments
                .upload_to_contact(&to, &mut file, &metadata.into())
                .await?;
            Ok(stored.into())
        })
        .await
    }

    /// Encrypts the file at `path` and stores it on the group's relay for
    /// every other member. Send it with `send_group_message`.
    #[uniffi::method(default(transfer = None))]
    pub async fn upload_group_attachment(
        &self,
        group_id: String,
        path: String,
        metadata: AttachmentMetadata,
        transfer: Option<Arc<AttachmentTransfer>>,
    ) -> Result<Attachment, MessagingError> {
        let _ended = transfer.clone().map(EndsWith);
        self.transfer(transfer, |attachments| async move {
            let mut file = File::open(path)?;
            let stored = attachments
                .upload_to_group(&group_id, &mut file, &metadata.into())
                .await?;
            Ok(stored.into())
        })
        .await
    }

    /// Fetches a received attachment, checks it, and writes it to `path`,
    /// replacing a file there. `path` is complete or untouched. Each fetch
    /// uses one of the relay's three reads. Only this user's relays and their
    /// groups' are contacted.
    #[uniffi::method(default(transfer = None))]
    pub async fn fetch_attachment(
        &self,
        attachment: Attachment,
        path: String,
        transfer: Option<Arc<AttachmentTransfer>>,
    ) -> Result<(), MessagingError> {
        let _ended = transfer.clone().map(EndsWith);
        let pointer = attachment.pointer()?;
        self.transfer(transfer, |attachments| async move {
            attachments
                .fetch_to_file(&pointer, &PathBuf::from(path))
                .await
        })
        .await
    }
}

impl MessagingClient {
    /// Runs one transfer on the client's own runtime, so the host's executor
    /// does no network or file work, and `close` can end it.
    async fn transfer<T, F>(
        &self,
        handle: Option<Arc<AttachmentTransfer>>,
        work: impl FnOnce(Attachments) -> F,
    ) -> Result<T, MessagingError>
    where
        T: Send + 'static,
        F: Future<Output = Result<T, AttachmentError>> + Send + 'static,
    {
        let mut attachments =
            self.with(|client| Ok(Attachments::new(client.clone(), self.tls.clone())))?;
        if let Some(handle) = handle.clone() {
            attachments = attachments.reporting(move |done, total| handle.report(done, total));
        }
        let work = work(attachments);
        self.on_runtime(async move {
            let Some(handle) = handle else {
                return work.await.map_err(MessagingError::from);
            };
            tokio::select! {
                biased;
                () = handle.cancelled() => Err(MessagingError::Cancelled),
                done = work => done.map_err(MessagingError::from),
            }
        })
        .await?
    }

    /// Runs `work` on the client's own runtime, until it is done or `close`.
    pub(super) async fn on_runtime<T: Send + 'static>(
        &self,
        work: impl Future<Output = T> + Send + 'static,
    ) -> Result<T, MessagingError> {
        let (answer, answered) = tokio::sync::oneshot::channel();
        {
            let mut relays = self.relays.lock().expect("relays lock");
            self.with(|_| {
                let _entered = relays.runtime()?.enter();
                self.transfers.spawn(async move {
                    let _ = answer.send(work.await);
                });
                Ok(())
            })?;
        }
        answered.await.map_err(|_| MessagingError::Closed)
    }
}

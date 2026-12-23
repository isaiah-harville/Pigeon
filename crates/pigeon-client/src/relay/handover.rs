// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Moves old messages between this user's devices, as attachments to a mailbox.
//! The client says what to move and is locked only between network steps.

use std::io::Cursor;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use pigeon_core::MemberId;
use tokio::time::{sleep, timeout};
use zeroize::Zeroizing;

use super::{Hub, Update};
use crate::attachment::link::{Connector, TlsConnector};
use crate::attachment::transfer::{self, Progress, Scope};
use crate::attachment::{AttachmentError, AttachmentMetadata};
use crate::client::approval::{Fetch, Fetched, Job, Upload};
use crate::client::Client;

/// How often the client is asked for work. Its own events bring most of it,
/// which the hub does not see.
const SWEEP: Duration = Duration::from_secs(5);
const AFTER_FAILURE: Duration = Duration::from_secs(30);
/// What a relay sees of any attachment without a type.
const MEDIA_TYPE: &str = "application/octet-stream";

impl Hub {
    pub(super) async fn run_handover(self) {
        let courier = Courier {
            client: self.client.clone(),
            relays: TlsConnector {
                tls: self.tls.clone(),
            },
        };
        loop {
            match courier.carry_all().await {
                Ok(0) => {}
                Ok(_) => {
                    self.updates.send(Update::EventsReady);
                    self.kick();
                }
                Err(error) => {
                    self.status(format!("old messages wait: {error}"));
                    sleep(AFTER_FAILURE).await;
                }
            }
            let _ = timeout(SWEEP, self.handover_changed.notified()).await;
        }
    }
}

/// `relays` is the network, or a stand-in in tests.
pub(crate) struct Courier<C> {
    pub(crate) client: Arc<Mutex<Client>>,
    pub(crate) relays: C,
}

impl<C: Connector> Courier<C> {
    /// Moves what can be moved now, and returns how many bundles that was. One
    /// device out of reach does not keep the others waiting.
    pub(crate) async fn carry_all(&self) -> Result<usize, AttachmentError> {
        let devices = self.client.lock().unwrap().devices_to_hand_over()?;
        let mut moved = 0;
        let mut failure = None;
        for device in devices {
            match self.carry(&device).await {
                Ok(count) => moved += count,
                Err(error) => failure = Some(error),
            }
        }
        match failure {
            Some(error) if moved == 0 => Err(error),
            _ => Ok(moved),
        }
    }

    async fn carry(&self, device: &MemberId) -> Result<usize, AttachmentError> {
        for moved in 0.. {
            let job = self.client.lock().unwrap().next_job(device)?;
            match job {
                None => return Ok(moved),
                Some(Job::Upload(upload)) => self.upload(upload).await?,
                Some(Job::Fetch(fetch)) => self.fetch(fetch).await?,
            }
        }
        Ok(0)
    }

    async fn upload(&self, upload: Upload) -> Result<(), AttachmentError> {
        let scope = Scope::Mailbox {
            recipient: upload.mailbox,
        };
        let metadata = AttachmentMetadata {
            media_type: MEDIA_TYPE.into(),
            ..Default::default()
        };
        let entries = transfer::upload(
            &self.relays,
            &upload.relays,
            &scope,
            &mut Cursor::new(&upload.bundle.bytes),
            &metadata,
            &Progress::default(),
        )
        .await?;
        Ok(self.client.lock().unwrap().uploaded(&upload, &entries)?)
    }

    async fn fetch(&self, fetch: Fetch) -> Result<(), AttachmentError> {
        let mut bytes = Zeroizing::new(Vec::new());
        let pointer = fetch.entries.pointer();
        let got = transfer::fetch(&self.relays, pointer, &mut *bytes, &Progress::default()).await;
        let fetched = match got {
            Ok(()) => Fetched::Bytes(bytes),
            Err(AttachmentError::Missing | AttachmentError::Corrupt) => Fetched::Gone,
            Err(error) => return Err(error),
        };
        Ok(self.client.lock().unwrap().fetched(&fetch, fetched)?)
    }
}

// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! The embeddable messaging SDK: `pigeon-client` behind UniFFI, built only
//! with the `sdk` feature, so the app's bridge links none of it.
//!
//! A [`MessagingClient`] owns a sealed vault in a host-chosen directory and,
//! while started, a tokio runtime that keeps its relay connections. Calls
//! that change state wake the connections themselves. Events reach the host
//! at least once: it waits on [`MessagingClient::next_update`], drains
//! [`MessagingClient::next_event`], records each event durably, and then
//! calls [`MessagingClient::ack`].

mod changes;
mod error;
mod event;
mod groups;
mod link_preview;
mod types;
mod wake;

use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};

use pigeon_client::card;
use pigeon_client::client::{self, Attestation, Client, ClientError};
use pigeon_client::directory;
use pigeon_client::relay::{Hub, PushToken, Update};
use pigeon_client::tls::{self, ClientConfig, TlsRoots};
use pigeon_client::vault::{KdfCost, Vault};
use tokio::runtime::Runtime;
use tokio::sync::mpsc;

pub use changes::GroupReadMessage;
pub use error::MessagingError;
pub use event::{Event, EventBody, GroupChange};
pub use link_preview::LinkPreview;
pub use types::{
    BlockedMember, ClientUpdate, Contact, ContactRef, Group, Invite, InviteJoin, InviteMode,
    InviteProgress, JoinRequest, MessagingConfig, Relationship, TrustLevel,
};
pub use wake::{drain_mailbox_to_spool, SpoolDrain, WakeDrain};

/// Whether `storage_dir` holds a Pigeon identity, so a host knows whether to
/// `create` or `open`.
#[uniffi::export]
pub fn messaging_identity_exists(storage_dir: String) -> bool {
    Vault::exists(Path::new(&storage_dir))
}

#[derive(uniffi::Object)]
pub struct MessagingClient {
    client: Arc<Mutex<Client>>,
    tls: Arc<ClientConfig>,
    relay_ca_file: Option<String>,
    push_token: Mutex<Option<PushToken>>,
    updates_sender: mpsc::UnboundedSender<Update>,
    updates: tokio::sync::Mutex<mpsc::UnboundedReceiver<Update>>,
    online: Mutex<Option<Online>>,
}

/// The relay connections of a started client. Dropping the runtime ends
/// every connection task.
struct Online {
    hub: Hub,
    runtime: Runtime,
}

#[uniffi::export]
impl MessagingClient {
    /// Creates a new identity named `name` that reads and advertises
    /// `relays` (`wss://` URLs). Fails if the storage directory already
    /// holds one. Blocks while Argon2id stretches the passphrase.
    #[uniffi::constructor]
    pub fn create(
        config: MessagingConfig,
        name: String,
        relays: Vec<String>,
    ) -> Result<Arc<Self>, MessagingError> {
        client::validate_relays(&relays).map_err(|error| MessagingError::Invalid {
            message: error.to_string(),
        })?;
        let tls = relay_tls(config.relay_ca_file.as_deref())?;
        let vault = Vault::create(
            Path::new(&config.storage_dir),
            &config.passphrase,
            KdfCost::default(),
        )?;
        let client = Client::create(Arc::new(vault), &name, relays)?;
        Ok(Self::assemble(client, tls, config.relay_ca_file))
    }

    /// Opens the identity in the storage directory. Events the host had not
    /// acknowledged before are returned by `next_event` again.
    #[uniffi::constructor]
    pub fn open(config: MessagingConfig) -> Result<Arc<Self>, MessagingError> {
        let tls = relay_tls(config.relay_ca_file.as_deref())?;
        let vault = Vault::open(Path::new(&config.storage_dir), &config.passphrase)?;
        let client = Client::open(Arc::new(vault))?;
        Ok(Self::assemble(client, tls, config.relay_ca_file))
    }

    /// Connects to this user's relays, each group's relay, and each invite
    /// inbox, and starts delivering. Starting a started client does nothing.
    pub fn start(&self) -> Result<(), MessagingError> {
        let mut online = self.online.lock().expect("online state lock");
        if online.is_some() {
            return Ok(());
        }
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("pigeon-sdk")
            .enable_all()
            .build()
            .map_err(|error| MessagingError::Relay {
                message: format!("could not start the relay runtime: {error}"),
            })?;
        let hub = Hub::new(
            self.client.clone(),
            self.updates_sender.clone(),
            self.tls.clone(),
        );
        hub.set_push_token(self.push_token.lock().expect("push token lock").clone());
        {
            let _entered = runtime.enter();
            hub.start(true);
        }
        *online = Some(Online { hub, runtime });
        Ok(())
    }

    /// Closes every relay connection. The vault stays open, and anything
    /// queued is sent after the next `start`.
    pub fn stop(&self) {
        if let Some(online) = self.online.lock().expect("online state lock").take() {
            online.runtime.shutdown_background();
        }
    }

    pub fn is_started(&self) -> bool {
        self.online.lock().expect("online state lock").is_some()
    }

    /// Waits for the next update from the relay connections. Updates queue
    /// while nobody waits, so none is lost between calls.
    pub async fn next_update(&self) -> ClientUpdate {
        let mut updates = self.updates.lock().await;
        updates
            .recv()
            .await
            .expect("the client holds a sender for its own updates")
            .into()
    }

    /// The oldest event the host has not acknowledged, or nothing. The same
    /// event, with the same id, comes back until it is acknowledged, also
    /// after the client is reopened.
    pub fn next_event(&self) -> Result<Option<Event>, MessagingError> {
        Ok(self.change(|client| client.next_event())?.map(Into::into))
    }

    /// Records that the host stored event `id`. Only then does the client
    /// send a delivery receipt and let the core forget the event.
    pub fn ack(&self, id: String) -> Result<(), MessagingError> {
        self.change(|client| client.ack(&id))
    }

    /// Hex of this user's member id.
    pub fn member_id(&self) -> String {
        hex::encode(self.lock().member_id().as_bytes())
    }

    pub fn name(&self) -> String {
        self.lock().name().to_owned()
    }

    pub fn relays(&self) -> Vec<String> {
        self.lock().relays().to_vec()
    }

    /// This user's contact card, encoded.
    pub fn card(&self) -> Result<Vec<u8>, MessagingError> {
        Ok(self.lock().card()?)
    }

    /// The card as a `https://pigeonwire.app/contact#card=` link.
    pub fn card_link(&self) -> Result<String, MessagingError> {
        Ok(card::share_link(&self.lock().card()?))
    }

    /// The card as the base64 payload of an in-person QR code.
    pub fn card_qr_payload(&self) -> Result<String, MessagingError> {
        Ok(card::qr_payload(&self.lock().card()?))
    }

    /// Replaces the relays this user reads and advertises, and sends the new
    /// card to every contact. A started client reconnects to the new set.
    pub fn set_relays(&self, relays: Vec<String>) -> Result<(), MessagingError> {
        self.change(|client| client.set_relays(relays))?;
        if self.is_started() {
            self.stop();
            self.start()?;
        }
        Ok(())
    }

    pub fn contacts(&self) -> Vec<Contact> {
        self.lock()
            .contacts()
            .iter()
            .cloned()
            .map(Into::into)
            .collect()
    }

    /// Contacts whose message request waits for an answer, oldest first.
    pub fn requests(&self) -> Vec<Contact> {
        self.lock().requests().cloned().map(Into::into).collect()
    }

    pub fn blocked(&self) -> Vec<BlockedMember> {
        self.lock()
            .blocked()
            .iter()
            .cloned()
            .map(Into::into)
            .collect()
    }

    /// Adds a contact from a card link or QR payload. `mutual` means both
    /// people scanned each other in person: they are verified and message
    /// freely. Otherwise the first message is a request the other accepts.
    pub fn add_contact(&self, card: String, mutual: bool) -> Result<Contact, MessagingError> {
        Ok(self
            .change(|client| client.add_contact(&card, mutual))?
            .into())
    }

    /// Adds the contact the host's key directory `directory` holds for
    /// `account`. They message directly and the contact shows as vouched by
    /// that directory (ADR 0008). A different card for the same account
    /// later adds a second contact and a `DirectoryKeyChanged` event.
    pub fn add_vouched_contact(
        &self,
        card: Vec<u8>,
        directory: String,
        account: String,
    ) -> Result<Contact, MessagingError> {
        let attestation = Attestation::new(&card, &directory, &account)?;
        Ok(self
            .change(|client| client.add_vouched_contact(&attestation))?
            .into())
    }

    /// The safety number two people compare to verify each other.
    pub fn safety_number(&self, member_id: String) -> Result<String, MessagingError> {
        let client = self.lock();
        let contact = find_contact(&client, &member_id)?;
        Ok(client.safety_number(&contact)?)
    }

    /// Records that the user compared the safety number with this contact.
    pub fn mark_verified(&self, member_id: String) -> Result<(), MessagingError> {
        self.change(|client| {
            find_contact(client, &member_id)?;
            client.mark_verified(&member_id)
        })
    }

    pub fn rename_contact(&self, member_id: String, name: String) -> Result<(), MessagingError> {
        self.change(|client| {
            find_contact(client, &member_id)?;
            client.rename(&member_id, &name)
        })
    }

    /// Queues a text and returns its message id. Its `Sent` and `Delivered`
    /// events name that id.
    pub fn send_text(&self, member_id: String, text: String) -> Result<String, MessagingError> {
        self.change(|client| {
            let contact = find_contact(client, &member_id)?;
            client.send_text(&contact, &text)
        })
    }

    /// Accepts a message request and returns the acceptance's id.
    pub fn accept_request(&self, member_id: String) -> Result<String, MessagingError> {
        self.change(|client| {
            let contact = find_contact(client, &member_id)?;
            client.accept_request(&contact)
        })
    }

    /// Declines a message request without telling the requester.
    pub fn decline_request(&self, member_id: String) -> Result<(), MessagingError> {
        self.change(|client| {
            let contact = find_contact(client, &member_id)?;
            client.decline_request(&contact)
        })
    }

    pub fn block(&self, member_id: String) -> Result<(), MessagingError> {
        self.change(|client| {
            let contact = find_contact(client, &member_id)?;
            client.block(&contact)
        })
    }

    pub fn unblock(&self, member_id: String) -> Result<(), MessagingError> {
        self.change(|client| {
            let blocked = client
                .blocked()
                .iter()
                .find(|blocked| blocked.member_id == member_id)
                .cloned()
                .ok_or_else(|| ClientError::UnknownContact(member_id.clone()))?;
            client.unblock(&blocked)
        })
    }
}

impl MessagingClient {
    fn assemble(
        client: Client,
        tls: Arc<ClientConfig>,
        relay_ca_file: Option<String>,
    ) -> Arc<Self> {
        let (updates_sender, updates) = mpsc::unbounded_channel();
        Arc::new(Self {
            client: Arc::new(Mutex::new(client)),
            tls,
            relay_ca_file,
            push_token: Mutex::new(None),
            updates_sender,
            updates: tokio::sync::Mutex::new(updates),
            online: Mutex::new(None),
        })
    }

    fn lock(&self) -> MutexGuard<'_, Client> {
        self.client.lock().expect("client lock")
    }

    /// Runs a command that may give the relay connections work, and wakes
    /// them.
    fn change<T>(
        &self,
        command: impl FnOnce(&mut Client) -> Result<T, ClientError>,
    ) -> Result<T, MessagingError> {
        let result = command(&mut self.lock());
        if let Some(online) = self.online.lock().expect("online state lock").as_ref() {
            online.hub.kick();
        }
        Ok(result?)
    }
}

impl Drop for MessagingClient {
    fn drop(&mut self) {
        self.stop();
    }
}

fn relay_tls(relay_ca_file: Option<&str>) -> Result<Arc<ClientConfig>, MessagingError> {
    let roots = match relay_ca_file {
        Some(path) => TlsRoots::with_pem_file(Path::new(path))
            .map_err(|message| MessagingError::Invalid { message })?,
        None => TlsRoots::WebPki,
    };
    tls::client_config(&roots).map_err(|message| MessagingError::Invalid { message })
}

/// The contact with exactly this member id.
fn find_contact(client: &Client, member_id: &str) -> Result<directory::Contact, ClientError> {
    client
        .contacts()
        .iter()
        .find(|contact| contact.member_id == member_id)
        .cloned()
        .ok_or_else(|| ClientError::UnknownContact(member_id.to_owned()))
}

// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! The embeddable messaging SDK: `pigeon-client` behind UniFFI, built only
//! with the `sdk` feature, so the app's bridge links none of it.
//!
//! A [`MessagingClient`] owns a sealed vault in a host-chosen directory and,
//! while started, a tokio runtime that keeps its relay connections. Calls
//! that change state wake the connections themselves. Events reach the host
//! at least once: it waits on an [`UpdateListener`], drains
//! [`MessagingClient::next_event`], records each event durably, and then
//! calls [`MessagingClient::ack`]. [`MessagingClient::close`] ends it.

mod attachments;
mod backup;
mod changes;
mod connections;
mod contacts;
mod content;
mod error;
mod event;
mod group_upgrade;
mod groups;
#[cfg(feature = "history")]
pub mod history;
mod host_keys;
mod import;
mod link_preview;
mod linking;
mod messages;
mod person_event;
mod persons;
mod state_export;
mod transfer;
mod types;
mod updates;
mod wake;

use std::future::Future;
use std::path::Path;
use std::sync::{Arc, Mutex, RwLock};

use pigeon_client::card;
use pigeon_client::client::{self, Client, ClientError};
use pigeon_client::relay::{Hub, Updates};
use pigeon_client::tasks::Tasks;
use pigeon_client::tls::{self, ClientConfig, TlsRoots};
use pigeon_client::vault::{KdfCost, Vault};
use tokio::runtime::Runtime;

pub use attachments::{Attachment, AttachmentMetadata};
use backup::exclude_from_backup;
pub use changes::GroupReadMessage;
pub use connections::{GroupRelayState, RelayProbe, RelayState, RelayStatus, probe_relay};
use contacts::find_contact;
pub use error::MessagingError;
pub use event::{Event, EventBody, GroupChange};
pub use group_upgrade::{GroupUpgrade, GroupUpgradeStep};
pub use host_keys::{HostKeysConfig, erase_messaging_storage};
pub use import::{
    AppState, ImportedBlock, ImportedContact, ImportedDroppedRelay, ImportedFormerRelay,
};
pub use link_preview::LinkPreview;
pub use linking::{LinkOffer, LinkStep, LinkedDevice, PendingLink, Unlinked};
pub use messages::new_message_id;
pub use person_event::{
    DirectoryAccount, GroupDeviceChange, HistoryDirection, HistoryTransfer, OwnAction, PersonEvent,
};
use persons::recipient;
pub use persons::{DeviceListInfo, Person, PersonDevice, PinnedDirectory, directory_key_id};
pub use transfer::{AttachmentTransfer, TransferProgress};
pub use types::{
    BlockedMember, ClientUpdate, Contact, ContactRef, Group, GroupPerson, HeldChange, Invite,
    InviteJoin, InviteMode, InviteProgress, JoinRequest, MemberRef, MessagingConfig, Relationship,
    TrustLevel,
};
pub use updates::UpdateListener;
pub use wake::{SpoolDrain, WakeDrain, drain_mailbox_to_spool};

/// Whether `storage_dir` holds a Pigeon identity, so a host knows whether to
/// `create` or `open`.
#[uniffi::export]
pub fn messaging_identity_exists(storage_dir: String) -> bool {
    Vault::exists(Path::new(&storage_dir))
}

/// Ends when the host calls [`MessagingClient::close`]. Every later call that
/// can fail then fails with `Closed`.
#[derive(uniffi::Object)]
pub struct MessagingClient {
    /// `None` once closed. A call holds the outer lock while it uses the
    /// client, so `close` waits for it.
    client: RwLock<Option<Arc<Mutex<Client>>>>,
    member_id: String,
    name: Mutex<String>,
    tls: Arc<ClientConfig>,
    relay_ca_file: Option<String>,
    updates: Updates,
    /// Attachment transfers, each holding the client until it ends.
    transfers: Tasks,
    #[cfg(feature = "history")]
    exchange: history::Exchange,
    /// Taken before `client` where both are.
    relays: Mutex<Relays>,
}

/// The runtime the relay connections and transfers run on, made when first
/// needed, and the connections while started.
#[derive(Default)]
struct Relays {
    runtime: Option<Runtime>,
    hub: Option<Hub>,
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
        client::validate_relays(&relays)?;
        let tls = relay_tls(config.relay_ca_file.as_deref())?;
        let storage = Path::new(&config.storage_dir);
        let vault = Vault::create(storage, &config.passphrase, KdfCost::default())?;
        exclude_from_backup(storage)?;
        let client = Client::create(Arc::new(vault), &name, relays)?;
        Ok(Self::assemble(client, tls, config.relay_ca_file))
    }

    /// Opens the identity in the storage directory. Events the host had not
    /// acknowledged before are returned by `next_event` again.
    #[uniffi::constructor]
    pub fn open(config: MessagingConfig) -> Result<Arc<Self>, MessagingError> {
        let tls = relay_tls(config.relay_ca_file.as_deref())?;
        let storage = Path::new(&config.storage_dir);
        let vault = Vault::open(storage, &config.passphrase)?;
        exclude_from_backup(storage)?;
        let client = Client::open(Arc::new(vault))?;
        Ok(Self::assemble(client, tls, config.relay_ca_file))
    }

    /// Connects to this user's relays, each group's relay, and each invite
    /// inbox, and starts delivering. Starting a started client does nothing.
    pub fn start(&self) -> Result<(), MessagingError> {
        self.start_relays(&mut self.relays.lock().expect("relays lock"))
    }

    /// Closes every relay connection and waits until each has ended. The
    /// client stays open, and anything queued is sent after the next `start`.
    pub fn stop(&self) {
        self.relays.lock().expect("relays lock").stop();
    }

    /// Ends the client for good: closes every relay connection, ends every
    /// listener, history sync, and attachment transfer, waits for calls in progress, and
    /// releases the storage directory, so it can be opened again as soon as
    /// this returns. Unacknowledged events come back then. Closing twice does
    /// nothing.
    pub fn close(&self) {
        self.updates.close();
        #[cfg(feature = "history")]
        self.exchange.close();
        let mut relays = self.relays.lock().expect("relays lock");
        relays.stop();
        if let Some(runtime) = relays.runtime.take() {
            let transfers = self.transfers.clone();
            finish_on(&runtime, async move { transfers.stop().await });
            #[cfg(feature = "history")]
            finish_on(&runtime, self.exchange.ended());
            runtime.shutdown_background();
        }
        *self.client.write().expect("client lock") = None;
    }

    pub fn is_started(&self) -> bool {
        self.relays.lock().expect("relays lock").hub.is_some()
    }

    /// A listener for updates from the relay connections. Each listener gets
    /// every update, starting with `EventsReady` for events already pending.
    pub fn listen(&self) -> Arc<UpdateListener> {
        UpdateListener::of(self.updates.listen())
    }

    /// The oldest event the host has not acknowledged, or nothing. The same
    /// event, with the same id, comes back until it is acknowledged, also
    /// after the client is reopened.
    pub fn next_event(&self) -> Result<Option<Event>, MessagingError> {
        Ok(self.change(|client| client.next_event())?.map(Into::into))
    }

    /// Records that the host stored event `id`. Only then does the client
    /// send a delivery receipt and let the core forget the event. An id that
    /// is not pending, such as one acknowledged before, does nothing.
    pub fn ack(&self, id: String) -> Result<(), MessagingError> {
        self.change(|client| client.ack(&id))
    }

    /// Hex of this user's member id.
    pub fn member_id(&self) -> String {
        self.member_id.clone()
    }

    pub fn name(&self) -> String {
        self.name.lock().expect("name lock").clone()
    }

    /// Changes this user's display name, which later cards carry. Contacts who
    /// have an earlier card keep the name they have.
    pub fn set_name(&self, name: String) -> Result<(), MessagingError> {
        let name = self.change(|client| {
            client.set_name(&name)?;
            Ok(client.name().to_owned())
        })?;
        *self.name.lock().expect("name lock") = name;
        Ok(())
    }

    pub fn relays(&self) -> Result<Vec<String>, MessagingError> {
        self.read(|client| Ok(client.relays().to_vec()))
    }

    /// This user's contact card, encoded.
    pub fn card(&self) -> Result<Vec<u8>, MessagingError> {
        self.read(|client| client.card())
    }

    /// The card as a `https://pigeonwire.app/contact#card=` link.
    pub fn card_link(&self) -> Result<String, MessagingError> {
        Ok(card::share_link(&self.card()?))
    }

    /// The card as the base64 payload of an in-person QR code.
    pub fn card_qr_payload(&self) -> Result<String, MessagingError> {
        Ok(card::qr_payload(&self.card()?))
    }

    /// Replaces the relays this user reads and advertises, and sends the new
    /// card to every contact. A started client reconnects to the new set.
    pub fn set_relays(&self, relays: Vec<String>) -> Result<(), MessagingError> {
        self.change(|client| client.set_relays(relays))?;
        self.restart()
    }
}

impl MessagingClient {
    fn assemble(
        client: Client,
        tls: Arc<ClientConfig>,
        relay_ca_file: Option<String>,
    ) -> Arc<Self> {
        Arc::new(Self {
            member_id: hex::encode(client.member_id().as_bytes()),
            name: Mutex::new(client.name().to_owned()),
            client: RwLock::new(Some(Arc::new(Mutex::new(client)))),
            tls,
            relay_ca_file,
            updates: Updates::default(),
            transfers: Tasks::default(),
            #[cfg(feature = "history")]
            exchange: history::Exchange::default(),
            relays: Mutex::default(),
        })
    }

    /// Runs `call` with the open client. `close` waits until it returns.
    fn with<T>(
        &self,
        call: impl FnOnce(&Arc<Mutex<Client>>) -> Result<T, MessagingError>,
    ) -> Result<T, MessagingError> {
        let open = self.client.read().expect("client lock");
        call(open.as_ref().ok_or(MessagingError::Closed)?)
    }

    fn read<T>(
        &self,
        query: impl FnOnce(&Client) -> Result<T, ClientError>,
    ) -> Result<T, MessagingError> {
        self.with(|client| Ok(query(&client.lock().expect("client lock"))?))
    }

    /// Runs a command that may give the relay connections work, and wakes
    /// them.
    fn change<T>(
        &self,
        command: impl FnOnce(&mut Client) -> Result<T, ClientError>,
    ) -> Result<T, MessagingError> {
        let result = self.with(|client| Ok(command(&mut client.lock().expect("client lock"))?));
        if let Some(hub) = &self.relays.lock().expect("relays lock").hub {
            hub.kick();
        }
        result
    }

    /// Connects a started client again, with its current relays and token.
    fn restart(&self) -> Result<(), MessagingError> {
        let mut relays = self.relays.lock().expect("relays lock");
        if relays.hub.is_some() {
            relays.stop();
            self.start_relays(&mut relays)?;
        }
        Ok(())
    }

    fn start_relays(&self, relays: &mut Relays) -> Result<(), MessagingError> {
        self.with(|client| {
            if relays.hub.is_some() {
                return Ok(());
            }
            if client.lock().expect("client lock").is_exported() {
                return Err(ClientError::Exported.into());
            }
            let hub = Hub::new(client.clone(), self.updates.clone(), self.tls.clone());
            {
                let _entered = relays.runtime()?.enter();
                hub.start(true);
            }
            relays.hub = Some(hub);
            Ok(())
        })
    }
}

impl Drop for MessagingClient {
    fn drop(&mut self) {
        self.close();
    }
}

impl Relays {
    fn runtime(&mut self) -> Result<&Runtime, MessagingError> {
        if self.runtime.is_none() {
            let runtime = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .thread_name("pigeon-sdk")
                .enable_all()
                .build()
                .map_err(|error| MessagingError::Relay {
                    message: format!("could not start the relay runtime: {error}"),
                })?;
            self.runtime = Some(runtime);
        }
        Ok(self.runtime.as_ref().expect("made above"))
    }

    fn stop(&mut self) {
        if let (Some(hub), Some(runtime)) = (self.hub.take(), &self.runtime) {
            finish_on(runtime, async move { hub.stop().await });
        }
    }
}

/// Runs `work` on `runtime` and blocks until it is done. Unlike `block_on`,
/// it may be called from a thread that already runs a tokio runtime.
fn finish_on(runtime: &Runtime, work: impl Future<Output = ()> + Send + 'static) {
    let (done, finished) = std::sync::mpsc::channel::<()>();
    runtime.spawn(async move {
        work.await;
        drop(done);
    });
    let _ = finished.recv();
}

fn relay_tls(relay_ca_file: Option<&str>) -> Result<Arc<ClientConfig>, MessagingError> {
    relay_roots(relay_ca_file.map(Path::new))
        .and_then(|roots| tls::client_config(&roots))
        .map_err(|message| MessagingError::Invalid { message })
}

#[cfg(all(feature = "system-trust", target_vendor = "apple"))]
fn relay_roots(relay_ca_file: Option<&Path>) -> Result<TlsRoots, String> {
    relay_ca_file.map_or(
        Ok(TlsRoots::System(Vec::new())),
        TlsRoots::system_with_pem_file,
    )
}

#[cfg(not(all(feature = "system-trust", target_vendor = "apple")))]
fn relay_roots(relay_ca_file: Option<&Path>) -> Result<TlsRoots, String> {
    relay_ca_file.map_or(Ok(TlsRoots::WebPki), TlsRoots::with_pem_file)
}

// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Two users on one machine: Ada and Bob swap cards, Ada sends Bob a message
//! through a relay, and Ada sees it delivered.
//!
//! ```sh
//! PIGEON_RELAY_URL=wss://relay.example/ws cargo run -p pigeon-client --example quickstart
//! ```
//!
//! Set `PIGEON_RELAY_CA` to a PEM file when the relay's certificate chains to
//! a private CA.

// --8<-- [start:imports]
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use pigeon_client::card;
use pigeon_client::client::Client;
use pigeon_client::event::{Event, EventBody};
use pigeon_client::relay::{Hub, Listener, Update, Updates};
use pigeon_client::tls::{self, ClientConfig, TlsRoots};
use pigeon_client::vault::{KdfCost, Vault};

type Error = Box<dyn std::error::Error>;
// --8<-- [end:imports]

// --8<-- [start:open]
fn open_or_create(
    dir: &Path,
    passphrase: &str,
    name: &str,
    relays: Vec<String>,
) -> Result<Client, Error> {
    if Vault::exists(dir) {
        let vault = Vault::open(dir, passphrase)?;
        Ok(Client::open(Arc::new(vault))?)
    } else {
        let vault = Vault::create(dir, passphrase, KdfCost::default())?;
        Ok(Client::create(Arc::new(vault), name, relays)?)
    }
}
// --8<-- [end:open]

// --8<-- [start:online]
struct Online {
    client: Arc<Mutex<Client>>,
    hub: Hub,
    updates: Listener,
}

fn go_online(client: Client, tls: Arc<ClientConfig>) -> Online {
    let client = Arc::new(Mutex::new(client));
    let updates = Updates::default();
    let listener = updates.listen();
    let hub = Hub::new(client.clone(), updates, tls);
    hub.start(true);
    Online {
        client,
        hub,
        updates: listener,
    }
}
// --8<-- [end:online]

// --8<-- [start:events]
impl Online {
    async fn next_event(&mut self) -> Result<Event, Error> {
        loop {
            let event = self.client.lock().unwrap().next_event()?;
            if let Some(event) = event {
                return Ok(event);
            }
            match self.updates.next().await {
                Some(Update::EventsReady | Update::ConnectionsChanged) => {}
                Some(Update::Status(line)) => eprintln!("relay: {line}"),
                None => return Err("the updates were closed".into()),
            }
        }
    }

    async fn wait_for(&mut self, wanted: impl Fn(&EventBody) -> bool) -> Result<EventBody, Error> {
        loop {
            let event = self.next_event().await?;
            record(&event);
            self.client.lock().unwrap().ack(&event.id)?;
            if wanted(&event.body) {
                return Ok(event.body);
            }
        }
    }
}

fn record(event: &Event) {
    println!("recorded {}: {:?}", event.id, event.body);
}
// --8<-- [end:events]

// --8<-- [start:main]
#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Error> {
    let relay = std::env::var("PIGEON_RELAY_URL")
        .map_err(|_| "set PIGEON_RELAY_URL to a relay's wss:// URL")?;
    let roots = match std::env::var("PIGEON_RELAY_CA") {
        Ok(path) => TlsRoots::with_pem_file(Path::new(&path))?,
        Err(_) => TlsRoots::WebPki,
    };
    let tls = tls::client_config(&roots)?;

    let home = std::env::temp_dir().join(format!("pigeon-quickstart-{}", std::process::id()));
    let passphrase = "use a passphrase from the user or the platform keychain";
    let ada = open_or_create(&home.join("ada"), passphrase, "Ada", vec![relay.clone()])?;
    let bob = open_or_create(&home.join("bob"), passphrase, "Bob", vec![relay])?;

    let mut ada = go_online(ada, tls.clone());
    let mut bob = go_online(bob, tls);

    let bob_card = bob.client.lock().unwrap().card()?;
    let ada_card = ada.client.lock().unwrap().card()?;
    let bob_contact = ada
        .client
        .lock()
        .unwrap()
        .add_contact(&card::share_link(&bob_card), true)?;
    bob.client
        .lock()
        .unwrap()
        .add_contact(&card::share_link(&ada_card), true)?;
    bob.hub.kick();

    let sent = ada
        .client
        .lock()
        .unwrap()
        .send_text(&bob_contact, "hello, Bob")?;
    ada.hub.kick();

    let deadline = Duration::from_secs(30);
    let received = tokio::time::timeout(
        deadline,
        bob.wait_for(
            |body| matches!(body, EventBody::Message { message_id, .. } if *message_id == sent),
        ),
    )
    .await??;
    if let EventBody::Message { from, text, .. } = received {
        println!("Bob got {text:?} from {}", from.name);
    }
    tokio::time::timeout(
        deadline,
        ada.wait_for(
            |body| matches!(body, EventBody::Delivered { message_id, .. } if *message_id == sent),
        ),
    )
    .await??;
    println!("Ada saw it delivered");

    for user in [&ada, &bob] {
        user.hub.stop().await;
    }
    drop((ada, bob));
    std::fs::remove_dir_all(&home)?;
    Ok(())
}
// --8<-- [end:main]

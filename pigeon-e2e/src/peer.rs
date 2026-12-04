// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use pigeon_client::card;
use pigeon_client::engine::{Contact, Engine, HistoryEntry, Notice};
use pigeon_client::relay::{Event, Hub};
use pigeon_client::tls::ClientConfig;
use pigeon_client::vault::{KdfCost, Vault};
use tokio::runtime::Runtime;
use tokio::sync::mpsc::{self, UnboundedReceiver};

use crate::DEADLINE;

const PASSPHRASE: &str = "pigeon-e2e throwaway passphrase";
/// Argon2id at its cheapest: these vaults guard nothing and live seconds.
const KDF: KdfCost = KdfCost {
    m_cost_kib: 256,
    t_cost: 1,
    p_cost: 1,
};
const POLL: Duration = Duration::from_millis(10);

/// One `pigeon-client` user: a vault in its own directory, the engine over
/// it, and, while online, a relay hub on a runtime of its own so that
/// [`Peer::crash`] can stop every task at once, as a process exit would.
pub struct Peer {
    name: String,
    home: PathBuf,
    tls: Arc<ClientConfig>,
    engine: Option<Arc<Mutex<Engine>>>,
    online: Option<Online>,
    unclaimed: VecDeque<Event>,
}

struct Online {
    hub: Hub,
    events: UnboundedReceiver<Event>,
    runtime: Runtime,
}

impl Peer {
    pub fn create(home: PathBuf, name: &str, relays: Vec<String>, tls: Arc<ClientConfig>) -> Self {
        let vault = Vault::create(&home, PASSPHRASE, KDF).expect("create the peer's vault");
        let engine = Engine::create(vault, name, relays).expect("create identity");
        Self {
            name: name.into(),
            home,
            tls,
            engine: Some(Arc::new(Mutex::new(engine))),
            online: None,
            unclaimed: VecDeque::new(),
        }
    }

    pub fn home(&self) -> &Path {
        &self.home
    }

    pub fn engine(&self) -> MutexGuard<'_, Engine> {
        self.engine
            .as_ref()
            .unwrap_or_else(|| panic!("{} has crashed; reopen it first", self.name))
            .lock()
            .unwrap()
    }

    /// Starts receiving and sending, and waits until the relay has
    /// authenticated this peer's mailbox.
    pub fn go_online(&mut self) {
        self.start_hub();
        self.expect_status("its mailbox subscription", |status| {
            status.starts_with("receiving on")
        });
    }

    /// Starts the hub without waiting for the relay, for scenarios where it
    /// is expected to fail.
    pub fn start_hub(&mut self) {
        assert!(self.online.is_none(), "{} is already online", self.name);
        let engine = self
            .engine
            .clone()
            .unwrap_or_else(|| panic!("{} has crashed; reopen it first", self.name));
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .expect("start the peer's runtime");
        let (tx, events) = mpsc::unbounded_channel();
        let hub = Hub::new(engine, tx, self.tls.clone());
        {
            let _entered = runtime.enter();
            hub.start(true);
        }
        self.online = Some(Online {
            hub,
            events,
            runtime,
        });
    }

    /// Stops receiving and sending. The engine and its vault stay open.
    pub fn go_offline(&mut self) {
        self.online = None;
        self.unclaimed.clear();
    }

    /// Drops every event received so far, so a later wait sees only what
    /// happens after this call.
    pub fn forget_events(&mut self) {
        self.unclaimed.clear();
        if let Some(online) = &mut self.online {
            while online.events.try_recv().is_ok() {}
        }
    }

    /// Replaces the relays this peer reads its mailbox on and advertises on
    /// its card. They take effect the next time it goes online.
    pub fn set_relays(&self, relays: &[String]) {
        self.engine()
            .set_relays(relays.to_vec())
            .expect("set relays");
    }

    /// Stops every task and drops the engine and vault without any shutdown
    /// step, as if the process had died.
    pub fn crash(&mut self) {
        self.online = None;
        self.engine = None;
        self.unclaimed.clear();
    }

    /// Opens the vault again after [`Peer::crash`].
    pub fn reopen(&mut self) {
        assert!(self.engine.is_none(), "{} is still running", self.name);
        let vault = Vault::open(&self.home, PASSPHRASE).expect("reopen the peer's vault");
        let engine = Engine::open(vault).expect("reopen the peer's engine");
        self.engine = Some(Arc::new(Mutex::new(engine)));
    }

    /// This peer's card as its QR payload, the way an in-person swap shares it.
    pub fn card(&self) -> String {
        card::qr_payload(&self.engine().card().expect("card"))
    }

    /// Adds a contact from a card. `mutual` is an in-person swap; otherwise
    /// the first message is a request.
    pub fn add(&self, card: &str, mutual: bool) -> Contact {
        let contact = self
            .engine()
            .add_contact(card, mutual)
            .expect("add contact");
        self.kick();
        contact
    }

    pub fn contact(&self, name: &str) -> Contact {
        self.engine().resolve(name).expect("resolve contact")
    }

    /// Queues a text and wakes the outbox. Returns the message id.
    pub fn send(&self, to: &str, text: &str) -> String {
        let contact = self.contact(to);
        let id = self.engine().send_text(&contact, text).expect("send text");
        self.kick();
        id
    }

    pub fn accept(&self, from: &str) {
        let contact = self.contact(from);
        self.engine().accept(&contact).expect("accept request");
        self.kick();
    }

    pub fn safety_number(&self, with: &str) -> String {
        let contact = self.contact(with);
        self.engine()
            .safety_number(&contact)
            .expect("safety number")
    }

    pub fn history(&self, with: &str) -> Vec<HistoryEntry> {
        let member_id = self.contact(with).member_id;
        self.engine().history(&member_id).to_vec()
    }

    /// Waits for a notice and returns the time it took.
    pub fn expect(&mut self, what: &str, matches: impl Fn(&Notice) -> bool) -> Duration {
        self.expect_event(
            what,
            |event| matches!(event, Event::Notice(n) if matches(n)),
        )
    }

    /// Waits for a status line and returns it.
    pub fn expect_status(&mut self, what: &str, matches: impl Fn(&str) -> bool) -> String {
        let mut found = String::new();
        self.expect_event(what, |event| match event {
            Event::Status(status) if matches(status) => {
                found = status.clone();
                true
            }
            _ => false,
        });
        found
    }

    /// Waits until `condition` holds for the engine's state.
    pub fn wait_until(&self, what: &str, condition: impl Fn(&Engine) -> bool) -> Duration {
        let started = Instant::now();
        while !condition(&self.engine()) {
            if started.elapsed() > DEADLINE {
                panic!("{}: {what} did not happen within {DEADLINE:?}", self.name);
            }
            std::thread::sleep(POLL);
        }
        started.elapsed()
    }

    fn expect_event(&mut self, what: &str, mut matches: impl FnMut(&Event) -> bool) -> Duration {
        let started = Instant::now();
        if let Some(index) = self.unclaimed.iter().position(&mut matches) {
            self.unclaimed.remove(index);
            return started.elapsed();
        }
        let name = self.name.clone();
        let Online {
            runtime, events, ..
        } = self
            .online
            .as_mut()
            .unwrap_or_else(|| panic!("{name} is offline; it cannot receive {what}"));
        loop {
            let remaining = DEADLINE.saturating_sub(started.elapsed());
            let next =
                runtime.block_on(async { tokio::time::timeout(remaining, events.recv()).await });
            match next {
                Ok(Some(event)) if matches(&event) => return started.elapsed(),
                Ok(Some(event)) => self.unclaimed.push_back(event),
                Ok(None) | Err(_) => panic!(
                    "{name}: no {what} within {DEADLINE:?}; events meanwhile: {:?}",
                    self.unclaimed
                ),
            }
        }
    }

    fn kick(&self) {
        if let Some(online) = &self.online {
            online.hub.kick();
        }
    }
}

// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use futures_util::FutureExt;
use pigeon_client::attachment::Attachments;
use pigeon_client::card;
use pigeon_client::client::{Attestation, Client};
use pigeon_client::directory::Contact;
use pigeon_client::event::{Event, EventBody};
use pigeon_client::relay::{Hub, Listener, PushToken, Update, Updates};
use pigeon_client::tls::ClientConfig;
use pigeon_client::vault::{KdfCost, Vault};
use pigeon_core::SigningPublicKey;
use tokio::runtime::Runtime;

use crate::DEADLINE;

const PASSPHRASE: &str = "pigeon-e2e throwaway passphrase";
/// Argon2id at its cheapest: these vaults guard nothing and live seconds.
const KDF: KdfCost = KdfCost {
    m_cost_kib: 256,
    t_cost: 1,
    p_cost: 1,
};
const POLL: Duration = Duration::from_millis(10);

/// One `pigeon-client` user and its host: a vault in its own directory, the
/// client over it, and, while online, a relay hub on a runtime of its own so
/// that [`Peer::crash`] can stop every task at once, as a process exit would.
///
/// The host keeps every event it records in `recorded`, deduplicated by event
/// id, and acknowledges an event only after recording it. `recorded`
/// survives a crash, as a host's own durable store would.
pub struct Peer {
    name: String,
    home: PathBuf,
    tls: Arc<ClientConfig>,
    client: Option<Arc<Mutex<Client>>>,
    online: Option<Online>,
    recorded: Vec<Event>,
    /// (member id, message id) of each text this peer sent.
    sent: Vec<(String, String)>,
    unclaimed: VecDeque<EventBody>,
    statuses: VecDeque<String>,
}

struct Online {
    hub: Hub,
    updates: Listener,
    runtime: Runtime,
}

impl Peer {
    pub fn create(home: PathBuf, name: &str, relays: Vec<String>, tls: Arc<ClientConfig>) -> Self {
        let vault = Vault::create(&home, PASSPHRASE, KDF).expect("create the peer's vault");
        let client = Client::create(Arc::new(vault), name, relays).expect("create identity");
        Self {
            name: name.into(),
            home,
            tls,
            client: Some(Arc::new(Mutex::new(client))),
            online: None,
            recorded: Vec::new(),
            sent: Vec::new(),
            unclaimed: VecDeque::new(),
            statuses: VecDeque::new(),
        }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn home(&self) -> &Path {
        &self.home
    }

    pub fn client(&self) -> MutexGuard<'_, Client> {
        self.client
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
        let client = self
            .client
            .clone()
            .unwrap_or_else(|| panic!("{} has crashed; reopen it first", self.name));
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .expect("start the peer's runtime");
        let updates = Updates::default();
        let listener = updates.listen();
        let hub = Hub::new(client, updates, self.tls.clone());
        {
            let _entered = runtime.enter();
            hub.start(true);
        }
        self.online = Some(Online {
            hub,
            updates: listener,
            runtime,
        });
    }

    /// The APNs token this peer's relays get the next time it goes online.
    pub fn set_push_token(&self, token: Option<&str>) {
        let token = token.map(|token| PushToken::parse(token).expect("a hex push token"));
        self.client()
            .set_push_token(token)
            .expect("set the push token");
    }

    /// Stops receiving and sending. The client and its vault stay open.
    pub fn go_offline(&mut self) {
        self.online = None;
        self.unclaimed.clear();
        self.statuses.clear();
    }

    /// Records every event so far and drops them and every status line, so
    /// a later wait sees only what happens after this call.
    pub fn forget_events(&mut self) {
        self.drain();
        self.unclaimed.clear();
        self.statuses.clear();
    }

    /// Replaces the relays this peer reads its mailbox on and advertises on
    /// its card, and announces them to its contacts. They take effect the
    /// next time it goes online.
    pub fn set_relays(&self, relays: &[String]) {
        self.client()
            .set_relays(relays.to_vec())
            .expect("set relays");
    }

    /// Stops every task and drops the client and vault without any shutdown
    /// step, as if the process had died. What the host recorded is kept.
    pub fn crash(&mut self) {
        self.online = None;
        self.client = None;
        self.unclaimed.clear();
        self.statuses.clear();
    }

    /// Goes on with `client`, which another device of this user's would run.
    pub fn replace_client(&mut self, client: Client) {
        self.crash();
        self.client = Some(Arc::new(Mutex::new(client)));
    }

    /// Opens the vault again after [`Peer::crash`].
    pub fn reopen(&mut self) {
        assert!(self.client.is_none(), "{} is still running", self.name);
        let vault = Vault::open(&self.home, PASSPHRASE).expect("reopen the peer's vault");
        let client = Client::open(Arc::new(vault)).expect("reopen the peer's client");
        self.client = Some(Arc::new(Mutex::new(client)));
    }

    /// This peer's card as its QR payload, the way an in-person swap shares it.
    pub fn card(&self) -> String {
        card::qr_payload(&self.client().card().expect("card"))
    }

    /// Adds a contact from a card. `mutual` is an in-person swap; otherwise
    /// the first message is a request.
    pub fn add(&self, card: &str, mutual: bool) -> Contact {
        let contact = self
            .client()
            .add_contact(card, mutual)
            .expect("add contact");
        self.kick();
        contact
    }

    /// Adds the contact a host key directory vouched for: `card` is what the
    /// directory `directory` holds for `account`.
    pub fn vouch(&self, card: &[u8], directory: &str, account: &str) -> Contact {
        let attestation = Attestation::new(card, directory, account).expect("attestation");
        let contact = self
            .client()
            .add_vouched_contact(&attestation)
            .expect("add vouched contact");
        self.kick();
        contact
    }

    pub fn contact(&self, name: &str) -> Contact {
        self.client().resolve(name).expect("resolve contact")
    }

    /// Queues a text and wakes the outbox. Returns the message id.
    pub fn send(&mut self, to: &str, text: &str) -> String {
        let contact = self.contact(to);
        let id = self.client().send_text(&contact, text).expect("send text");
        self.sent.push((contact.member_id, id.clone()));
        self.kick();
        id
    }

    /// The ids of the texts this peer sent to `to`.
    pub fn sent_to(&self, to: &str) -> Vec<String> {
        let member_id = self.contact(to).member_id;
        self.sent
            .iter()
            .filter(|(to, _)| *to == member_id)
            .map(|(_, id)| id.clone())
            .collect()
    }

    pub fn accept(&self, from: &str) {
        let contact = self.contact(from);
        self.client()
            .accept_request(&contact)
            .expect("accept request");
        self.kick();
    }

    pub fn decline(&self, from: &str) {
        let contact = self.contact(from);
        self.client()
            .decline_request(&contact)
            .expect("decline request");
    }

    pub fn block(&self, name: &str) {
        let contact = self.contact(name);
        self.client().block(&contact).expect("block");
        self.kick();
    }

    pub fn unblock(&self, name: &str) {
        let entry = self
            .client()
            .blocked()
            .iter()
            .find(|entry| entry.name == name)
            .cloned()
            .unwrap_or_else(|| panic!("{}: {name} is not blocked", self.name));
        self.client().unblock(&entry).expect("unblock");
    }

    /// Names of the contacts whose message requests wait for an answer.
    pub fn requests(&self) -> Vec<String> {
        self.client()
            .requests()
            .map(|contact| contact.name.clone())
            .collect()
    }

    pub fn safety_number(&self, with: &str) -> String {
        let contact = self.contact(with);
        self.client()
            .safety_number(&contact)
            .expect("safety number")
    }

    /// Waits until `condition` holds for the client's state.
    pub fn wait_until(&self, what: &str, condition: impl Fn(&Client) -> bool) -> Duration {
        self.wait_until_within(DEADLINE, what, condition)
    }

    /// [`Peer::wait_until`] for work that takes longer than [`DEADLINE`],
    /// such as a large group forming in a debug build.
    pub fn wait_until_within(
        &self,
        limit: Duration,
        what: &str,
        condition: impl Fn(&Client) -> bool,
    ) -> Duration {
        let started = Instant::now();
        while !condition(&self.client()) {
            if started.elapsed() > limit {
                panic!("{}: {what} did not happen within {limit:?}", self.name);
            }
            std::thread::sleep(POLL);
        }
        started.elapsed()
    }

    /// Every event the host recorded, oldest first, each id once, after
    /// recording whatever is pending in the client.
    pub fn recorded(&mut self) -> &[Event] {
        if self.client.is_some() {
            self.drain();
        }
        &self.recorded
    }

    /// Waits until `condition` holds for the events the host recorded.
    pub fn wait_until_recorded(&mut self, what: &str, condition: impl Fn(&[Event]) -> bool) {
        let started = Instant::now();
        while !condition(self.recorded()) {
            if started.elapsed() > DEADLINE {
                panic!("{}: {what} did not happen within {DEADLINE:?}", self.name);
            }
            std::thread::sleep(POLL);
        }
    }

    /// Waits for an event the host has not seen before and returns the time
    /// it took. Every event is recorded and acknowledged on the way.
    pub fn expect(&mut self, what: &str, matches: impl Fn(&EventBody) -> bool) -> Duration {
        self.expect_within(DEADLINE, what, matches)
    }

    /// [`Peer::expect`] for what takes longer than [`DEADLINE`].
    pub fn expect_within(
        &mut self,
        limit: Duration,
        what: &str,
        matches: impl Fn(&EventBody) -> bool,
    ) -> Duration {
        let started = Instant::now();
        loop {
            self.drain();
            if let Some(index) = self.unclaimed.iter().position(&matches) {
                self.unclaimed.remove(index);
                return started.elapsed();
            }
            self.wait_for_update(what, started, limit);
        }
    }

    /// Waits for a status line and returns it. Events are recorded and
    /// acknowledged meanwhile, as a host does.
    pub fn expect_status(&mut self, what: &str, matches: impl Fn(&str) -> bool) -> String {
        let started = Instant::now();
        loop {
            self.drain();
            if let Some(index) = self.statuses.iter().position(|status| matches(status)) {
                return self.statuses.remove(index).unwrap();
            }
            self.wait_for_update(what, started, DEADLINE);
        }
    }

    /// The status lines that report a failure, such as a connection that the
    /// client backs off from, since the last [`Peer::forget_events`].
    pub fn troubles(&mut self) -> Vec<String> {
        let name = self.name.clone();
        let Online {
            runtime, updates, ..
        } = self
            .online
            .as_ref()
            .unwrap_or_else(|| panic!("{name} is offline; it reports nothing"));
        while let Some(Some(update)) = runtime.block_on(async { updates.next().now_or_never() }) {
            if let Update::Status(status) = update {
                self.statuses.push_back(status);
            }
        }
        let healthy = ["receiving on", "reading an invite inbox on"];
        self.statuses
            .iter()
            .filter(|status| !healthy.iter().any(|line| status.starts_with(line)))
            .cloned()
            .collect()
    }

    /// Takes the first event matching `matches` and records it, but does not
    /// acknowledge it: a host that dies between its own write and `ack`.
    /// Events before it are recorded and acknowledged.
    pub fn record_without_ack(
        &mut self,
        what: &str,
        matches: impl Fn(&EventBody) -> bool,
    ) -> Event {
        let started = Instant::now();
        loop {
            loop {
                let next = self.client().next_event().expect("next event");
                let Some(event) = next else { break };
                self.record(&event);
                if matches(&event.body) {
                    return event;
                }
                self.client().ack(&event.id).expect("acknowledge the event");
            }
            self.wait_for_update(what, started, DEADLINE);
        }
    }

    fn drain(&mut self) {
        loop {
            let next = self.client().next_event().expect("next event");
            let Some(event) = next else { return };
            if self.record(&event) {
                self.unclaimed.push_back(event.body.clone());
            }
            self.client().ack(&event.id).expect("acknowledge the event");
            self.kick();
        }
    }

    /// Returns whether it was new.
    pub fn record(&mut self, event: &Event) -> bool {
        if self.recorded.iter().any(|seen| seen.id == event.id) {
            return false;
        }
        self.recorded.push(event.clone());
        true
    }

    /// Waits for the hub's next update: a status line is kept, and events are
    /// left in the client for the caller to drain.
    fn wait_for_update(&mut self, what: &str, started: Instant, limit: Duration) {
        let name = self.name.clone();
        let Online {
            runtime, updates, ..
        } = self
            .online
            .as_mut()
            .unwrap_or_else(|| panic!("{name} is offline; it cannot receive {what}"));
        let remaining = limit.saturating_sub(started.elapsed());
        match runtime.block_on(async { tokio::time::timeout(remaining, updates.next()).await }) {
            Ok(Some(_)) if remaining.is_zero() => panic!(
                "{name}: no {what} within {limit:?} while updates kept arriving; statuses: {:?}",
                self.statuses
            ),
            Ok(Some(Update::Status(status))) => self.statuses.push_back(status),
            Ok(Some(Update::EventsReady | Update::ConnectionsChanged)) => {}
            Ok(None) | Err(_) => panic!(
                "{name}: no {what} within {limit:?}; events meanwhile: {:?}; statuses: {:?}",
                self.unclaimed, self.statuses
            ),
        }
    }

    /// Uploads and fetches over this peer's client and TLS configuration.
    pub fn attachments(&self) -> Attachments {
        let client = self
            .client
            .clone()
            .unwrap_or_else(|| panic!("{} has crashed; reopen it first", self.name));
        Attachments::new(client, self.tls.clone())
    }

    /// The relay coordinator's key, read from the group relay the way a
    /// client reads it before creating a group there.
    pub fn coordinator_key(&self, relay_url: &str) -> SigningPublicKey {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("start a runtime");
        runtime
            .block_on(pigeon_client::group_relay::coordinator_key(
                relay_url, &self.tls,
            ))
            .unwrap_or_else(|error| panic!("{}: no coordinator key: {error}", self.name))
    }

    /// Hex of this peer's member id, as events name senders.
    pub fn member_id(&self) -> String {
        let id = self.client().member_id();
        id.as_bytes()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }

    /// The hub's view of each relay connection.
    pub fn hub(&self) -> &Hub {
        &self
            .online
            .as_ref()
            .unwrap_or_else(|| panic!("{} is offline", self.name))
            .hub
    }

    /// Wakes the outbox and the group relay connections.
    pub fn kick(&self) {
        if let Some(online) = &self.online {
            online.hub.kick();
        }
    }
}

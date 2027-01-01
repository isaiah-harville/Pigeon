// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! How the relay connections are doing, checking a relay before using it, and
//! connecting again.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use pigeon_client::client::Client;
use pigeon_client::relay::{self, LinkError, Listener};
use pigeon_client::tls::ClientConfig;
use tokio::time::{Instant, timeout_at};

use super::{MessagingClient, MessagingError, relay_tls};

#[derive(uniffi::Enum, Clone, Debug, PartialEq, Eq)]
pub enum RelayState {
    /// The client is not started.
    Stopped,
    /// The first attempt since `start` is under way.
    Connecting,
    /// Authenticated and receiving.
    Online,
    /// The last attempt failed. The client keeps trying. `reason` starts with
    /// `certificate refused: ` if and only if the relay's certificate was not
    /// accepted.
    Offline { reason: String },
    /// The relay and this SDK have no protocol in common, so nothing can be
    /// received there until the relay's operator or this app updates.
    Incompatible {
        min_protocol: u32,
        max_protocol: u32,
    },
}

/// A relay this user reads.
#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct RelayStatus {
    pub url: String,
    pub state: RelayState,
    /// The user dropped it, and it is read only until contacts have moved on.
    pub dropped: bool,
}

#[derive(uniffi::Enum, Clone, Debug, PartialEq, Eq)]
pub enum GroupRelayState {
    Connecting,
    Online,
    /// The last attempt failed. The client keeps trying. `reason` is as in
    /// `RelayState`.
    Offline {
        reason: String,
    },
    /// The group is being set up on its relay.
    Registering,
    /// The relay has no room for the group. The client keeps trying.
    Full,
}

/// What `probe_relay` found.
#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct RelayProbe {
    /// How long the relay took to answer.
    pub milliseconds: u32,
    /// The protocol it chose.
    pub protocol: u32,
}

#[uniffi::export]
impl MessagingClient {
    /// Every relay this user reads, the advertised ones first. Read it again
    /// on each `ConnectionsChanged`.
    pub fn relay_states(&self) -> Result<Vec<RelayStatus>, MessagingError> {
        let relays = self.relays.lock().expect("relays lock");
        let states = relays.hub.as_ref().map(|hub| hub.relay_states());
        self.read(|client| {
            Ok(client
                .reading_relays()
                .into_iter()
                .map(|url| RelayStatus {
                    state: match &states {
                        None => RelayState::Stopped,
                        Some(states) => states
                            .get(&url)
                            .cloned()
                            .map_or(RelayState::Connecting, Into::into),
                    },
                    dropped: client.is_draining(&url),
                    url,
                })
                .collect())
        })
    }

    /// Each connected group's relay connection, by group id. Empty while the
    /// client is not started.
    pub fn group_relay_states(&self) -> HashMap<String, GroupRelayState> {
        let relays = self.relays.lock().expect("relays lock");
        relays.hub.as_ref().map_or_else(HashMap::new, |hub| {
            hub.group_relay_states()
                .into_iter()
                .map(|(group_id, state)| (group_id, state.into()))
                .collect()
        })
    }

    /// Connects a started client again now instead of at its next retry. Call
    /// it when the device's network comes back or changes. It blocks shortly.
    pub fn reconnect(&self) -> Result<(), MessagingError> {
        self.restart()
    }

    /// Whether something for the user's other devices waits for a relay. Copies
    /// for them leave up to 30 seconds late, so when your app goes to the
    /// background, ask the system for time until this is false.
    pub fn has_copies_to_send(&self) -> Result<bool, MessagingError> {
        self.read(Client::has_copies_to_send)
    }

    /// Clears the push token and waits up to `budget_ms` until each of this
    /// user's relays forgot it. Returns the relays that did not confirm.
    /// Call it on a started client, before erasing the identity: nobody can
    /// take the token back afterwards. Otherwise `set_push_token` is enough,
    /// since the client goes on telling the relays, also after a relaunch.
    pub async fn unregister_push(&self, budget_ms: u32) -> Result<Vec<String>, MessagingError> {
        let listener = self.updates.listen();
        self.set_push_token(None)?;
        let client = self.with(|client| Ok(client.clone()))?;
        self.on_runtime(async move {
            let deadline = Instant::now() + Duration::from_millis(budget_ms.into());
            forgotten(&listener, deadline, || {
                client.lock().expect("client lock").relays_to_unregister()
            })
            .await
        })
        .await
    }
}

/// Connects to a relay the user may want, and leaves. It names no user, so
/// the relay learns only this device's network address. `relay_ca_file` is as
/// in `MessagingConfig`. Fails with `Relay` when nothing usable answers, with
/// a message that is as the reason in `RelayState`.
#[uniffi::export(default(relay_ca_file = None))]
pub async fn probe_relay(
    url: String,
    relay_ca_file: Option<String>,
) -> Result<RelayProbe, MessagingError> {
    pigeon_client::client::validate_relays(std::slice::from_ref(&url))?;
    let tls = relay_tls(relay_ca_file.as_deref())?;
    let (answer, answered) = tokio::sync::oneshot::channel();
    std::thread::spawn(move || {
        let _ = answer.send(probe(&url, &tls));
    });
    answered.await.map_err(|_| MessagingError::Relay {
        message: "the relay probe stopped".into(),
    })?
}

fn probe(url: &str, tls: &Arc<ClientConfig>) -> Result<RelayProbe, MessagingError> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| MessagingError::Relay {
            message: format!("could not start the probe runtime: {error}"),
        })?;
    let found = runtime
        .block_on(relay::probe(url, tls))
        .map_err(|error: LinkError| MessagingError::Relay {
            message: error.to_string(),
        })?;
    Ok(RelayProbe {
        milliseconds: u32::try_from(found.took.as_millis()).unwrap_or(u32::MAX),
        protocol: found.protocol,
    })
}

/// Waits until `pending` is empty or `deadline`, and returns what is left.
async fn forgotten(
    listener: &Listener,
    deadline: Instant,
    pending: impl Fn() -> Vec<String>,
) -> Vec<String> {
    loop {
        let left = pending();
        if left.is_empty() {
            return left;
        }
        match timeout_at(deadline, listener.next()).await {
            Ok(Some(_)) => {}
            Ok(None) | Err(_) => return pending(),
        }
    }
}

impl From<relay::RelayState> for RelayState {
    fn from(state: relay::RelayState) -> Self {
        use relay::RelayState as S;
        match state {
            S::Connecting => Self::Connecting,
            S::Online => Self::Online,
            S::Offline { reason } => Self::Offline { reason },
            S::Incompatible {
                min_protocol,
                max_protocol,
            } => Self::Incompatible {
                min_protocol,
                max_protocol,
            },
        }
    }
}

impl From<relay::GroupRelayState> for GroupRelayState {
    fn from(state: relay::GroupRelayState) -> Self {
        use relay::GroupRelayState as S;
        match state {
            S::Connecting => Self::Connecting,
            S::Online => Self::Online,
            S::Offline { reason } => Self::Offline { reason },
            S::Registering => Self::Registering,
            S::Full => Self::Full,
        }
    }
}

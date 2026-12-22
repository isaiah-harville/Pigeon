// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! How each relay connection is doing, for a host to show or act on.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};

use super::{LinkError, Update, Updates};

/// The mailbox subscription on one of this user's relays.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RelayState {
    /// The first attempt since the start is under way.
    Connecting,
    /// Authenticated and receiving.
    Online,
    /// The last attempt failed. The hub keeps trying.
    Offline { reason: String },
    /// The relay speaks no mailbox protocol this client does. Whoever is
    /// behind needs an update. The hub keeps trying.
    Incompatible {
        min_protocol: u32,
        max_protocol: u32,
    },
}

impl From<LinkError> for RelayState {
    fn from(error: LinkError) -> Self {
        match error {
            LinkError::Incompatible {
                min_protocol,
                max_protocol,
            } => Self::Incompatible {
                min_protocol,
                max_protocol,
            },
            LinkError::Failed(reason) => Self::Offline { reason },
        }
    }
}

/// A group's connection to its relay.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GroupRelayState {
    Online,
    Connecting,
    Offline {
        reason: String,
    },
    /// A new or moved group is being set up on its relay.
    Registering,
    /// The relay has no room for the group. The hub keeps trying.
    Full,
}

impl GroupRelayState {
    /// While a group moves it has two connections. The one further from
    /// working is the one to show.
    fn rank(&self) -> u8 {
        match self {
            Self::Online => 0,
            Self::Connecting => 1,
            Self::Offline { .. } => 2,
            Self::Registering => 3,
            Self::Full => 4,
        }
    }
}

type Id = [u8; 32];

#[derive(Default)]
struct States {
    relays: BTreeMap<String, RelayState>,
    /// By coordination id, with the group each serves.
    groups: HashMap<Id, (Id, GroupRelayState)>,
}

/// The states of one hub's connections. Every change sends
/// [`Update::ConnectionsChanged`].
#[derive(Clone)]
pub(crate) struct Connections {
    states: Arc<Mutex<States>>,
    updates: Updates,
}

impl Connections {
    pub(crate) fn new(updates: Updates) -> Self {
        Self {
            states: Arc::default(),
            updates,
        }
    }

    pub(crate) fn set_relay(&self, url: &str, state: RelayState) {
        self.change(|states| states.relays.insert(url.to_owned(), state.clone()) != Some(state));
    }

    pub(crate) fn drop_relay(&self, url: &str) {
        self.change(|states| states.relays.remove(url).is_some());
    }

    pub(crate) fn set_group(&self, coordination_id: Id, group_id: Id, state: GroupRelayState) {
        self.change(|states| {
            let state = (group_id, state);
            states.groups.insert(coordination_id, state.clone()) != Some(state)
        });
    }

    /// Forgets every group connection but those with an id `kept` accepts.
    pub(crate) fn retain_groups(&self, kept: impl Fn(&Id) -> bool) {
        self.change(|states| {
            let before = states.groups.len();
            states.groups.retain(|id, _| kept(id));
            states.groups.len() != before
        });
    }

    pub(crate) fn clear(&self) {
        self.change(|states| {
            let had = !states.relays.is_empty() || !states.groups.is_empty();
            *states = States::default();
            had
        });
    }

    pub(crate) fn relays(&self) -> BTreeMap<String, RelayState> {
        self.states.lock().unwrap().relays.clone()
    }

    /// Each connected group's state, by group id in hex.
    pub(crate) fn groups(&self) -> HashMap<String, GroupRelayState> {
        let mut groups: HashMap<String, GroupRelayState> = HashMap::new();
        for (group_id, state) in self.states.lock().unwrap().groups.values() {
            let id = hex::encode(group_id);
            if groups
                .get(&id)
                .is_none_or(|known| known.rank() < state.rank())
            {
                groups.insert(id, state.clone());
            }
        }
        groups
    }

    fn change(&self, change: impl FnOnce(&mut States) -> bool) {
        let changed = change(&mut self.states.lock().unwrap());
        if changed {
            self.updates.send(Update::ConnectionsChanged);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_moving_group_shows_the_connection_that_does_not_work_yet() {
        let connections = Connections::new(Updates::default());
        let group = [7; 32];
        connections.set_group([1; 32], group, GroupRelayState::Online);
        connections.set_group([2; 32], group, GroupRelayState::Registering);
        assert_eq!(
            connections.groups()[&hex::encode(group)],
            GroupRelayState::Registering
        );
        connections.retain_groups(|id| *id != [2; 32]);
        assert_eq!(
            connections.groups()[&hex::encode(group)],
            GroupRelayState::Online
        );
    }

    #[tokio::test]
    async fn only_a_real_change_is_reported() {
        let updates = Updates::default();
        let listener = updates.listen();
        assert_eq!(listener.next().await, Some(Update::EventsReady));
        let connections = Connections::new(updates.clone());
        connections.set_relay("wss://a.example/ws", RelayState::Online);
        assert_eq!(listener.next().await, Some(Update::ConnectionsChanged));
        connections.set_relay("wss://a.example/ws", RelayState::Online);
        updates.send(Update::Status("next".into()));
        assert_eq!(listener.next().await, Some(Update::Status("next".into())));
    }
}

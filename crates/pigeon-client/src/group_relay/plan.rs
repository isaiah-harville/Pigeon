// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Which group relay connections should exist for one core snapshot, and
//! what each should deliver: the app's `GroupRelayTransport.reconfigure` as a
//! pure function. The runtime applies the [`Plan`].

use std::collections::{BTreeMap, BTreeSet, HashMap};

use pigeon_core::{SIGNING_PUBLIC_KEY_BYTES, wire_proto as proto};

use super::wire::{Capability, ClientFrame};
use crate::route::{Action, RelayDelivery, RelayLink, relay_delivery};

/// A group relay connection's identity: the group, its relay, and the
/// capability this device authenticates with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub group_id: [u8; 32],
    pub coordination_id: [u8; 32],
    pub relay_url: String,
    /// `wss://<host>/group/ws` on the relay.
    pub endpoint: String,
    pub capability_public_key: Vec<u8>,
    pub capability_id: [u8; 32],
    /// The last coordinator receipt the core applied; coordinator fetches
    /// read after it.
    pub coordinator_sequence: u64,
    /// The core waits at a change it cannot check. It gets that change again
    /// before anything else.
    pub is_held: bool,
    /// The group moved to another mailbox. This one is read for the messages
    /// that others sent before they knew.
    pub is_former: bool,
}

impl Target {
    /// The target for a group this device can authenticate to: not
    /// dissolved, with a capability key and id, on a TLS relay.
    pub fn of(group: &proto::GroupState) -> Option<Self> {
        if group.dissolved || group.capability_public_key.len() != SIGNING_PUBLIC_KEY_BYTES {
            return None;
        }
        Some(Self {
            group_id: group.group_id.as_slice().try_into().ok()?,
            coordination_id: group.coordination_id.as_slice().try_into().ok()?,
            capability_id: group.capability_id.as_slice().try_into().ok()?,
            endpoint: endpoint(&group.relay_url)?,
            relay_url: group.relay_url.clone(),
            capability_public_key: group.capability_public_key.clone(),
            coordinator_sequence: group.coordinator_sequence,
            is_held: group.held_commit.is_some(),
            is_former: false,
        })
    }

    /// The targets for the mailboxes the group left, on the relay it was on.
    fn former(group: &proto::GroupState) -> Vec<Self> {
        let Some(current) = Self::of(group) else {
            return Vec::new();
        };
        group
            .former_mailboxes
            .iter()
            .filter_map(|former| {
                Some(Self {
                    coordination_id: former.coordination_id.as_slice().try_into().ok()?,
                    capability_id: former.capability_id.as_slice().try_into().ok()?,
                    endpoint: endpoint(&former.relay_url)?,
                    relay_url: former.relay_url.clone(),
                    coordinator_sequence: 0,
                    is_held: false,
                    is_former: true,
                    ..current.clone()
                })
            })
            .collect()
    }

    /// Whether a connection opened for `self` can keep serving `other`. The
    /// app compares these four fields too.
    fn same_endpoint(&self, other: &Self) -> bool {
        self.group_id == other.group_id
            && self.relay_url == other.relay_url
            && self.capability_public_key == other.capability_public_key
            && self.capability_id == other.capability_id
    }
}

/// The group relay endpoint for a relay URL, `wss://<authority>/group/ws`.
pub fn endpoint(relay_url: &str) -> Option<String> {
    tls_endpoint(relay_url, "/group/ws")
}

/// `path` on a relay URL's host: `https://` or `wss://` with a host and no
/// credentials or fragment, as `wss://<authority><path>`. Group relay URLs
/// and invite links are peer-supplied, so plain `ws://` is refused. Matches
/// the app's `GroupRelayEndpoint`.
pub(crate) fn tls_endpoint(relay_url: &str, path: &str) -> Option<String> {
    let (scheme, rest) = relay_url.split_once("://")?;
    if !matches!(scheme.to_ascii_lowercase().as_str(), "https" | "wss")
        || relay_url.contains('#')
        || relay_url.chars().any(char::is_whitespace)
    {
        return None;
    }
    let authority = rest.split(['/', '?']).next().unwrap_or_default();
    if authority.is_empty() || authority.starts_with(':') || authority.contains('@') {
        return None;
    }
    Some(format!("wss://{authority}{path}"))
}

/// One outbound item a group relay connection delivers.
#[derive(Clone, Debug, PartialEq)]
pub struct Effect {
    /// The core outbound item id, acknowledged once the relay confirms it.
    pub id: String,
    pub action: EffectAction,
}

impl Effect {
    /// A live item: sent once as a `signal`, or retired.
    pub fn is_live(&self) -> bool {
        matches!(
            self.action,
            EffectAction::Append {
                delivery: proto::OutboundDelivery::Live,
                ..
            }
        )
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum EffectAction {
    /// A group item: appended to the log, quietly or not, or for a live
    /// item, a `signal`.
    Append {
        ciphertext: Vec<u8>,
        delivery: proto::OutboundDelivery,
    },
    Register(proto::GroupRelayRegistration),
    /// A `replace_capabilities` or `revoke_group` frame. The relay has no
    /// frame for the other control kinds.
    Control(Control),
    /// A commit candidate for the relay coordinator to order.
    Submit {
        claimed_base_epoch: u64,
        candidate: Vec<u8>,
    },
    /// The core is missing coordinator receipts: fetch them after the
    /// connection's coordinator sequence.
    FetchCoordinator,
    /// A Welcome stored once for `readers` new members (ADR 0005).
    DepositWelcome {
        locator: [u8; 32],
        welcome: Vec<u8>,
        readers: u32,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub enum Control {
    Replace {
        expected_generation: u64,
        new_generation: u64,
        permanent_controller_public_key: Vec<u8>,
        capabilities: Vec<proto::GroupRelayCapability>,
    },
    Revoke {
        expected_generation: u64,
    },
}

impl Control {
    fn of(control: &proto::GroupRelayControl) -> Option<Self> {
        use proto::GroupRelayControlKind as Kind;
        match Kind::try_from(control.kind).ok()? {
            Kind::ReplaceAll => Some(Self::Replace {
                expected_generation: control.expected_generation,
                new_generation: control.new_generation,
                permanent_controller_public_key: control.permanent_controller_public_key.clone(),
                capabilities: control.capabilities.clone(),
            }),
            Kind::RevokeAll => Some(Self::Revoke {
                expected_generation: control.expected_generation,
            }),
            _ => None,
        }
    }
}

impl EffectAction {
    /// The frame that delivers this effect on a connection that speaks
    /// protocol 10 (`quiet_and_live`) or only 9. A coordinator fetch reads
    /// after `coordinator_sequence`, the group's sequence when it is sent. A
    /// live item is a `signal` even where the relay cannot take one, so it is
    /// never stored; the connection retires those before they get here.
    pub fn frame(&self, coordinator_sequence: u64, quiet_and_live: bool) -> ClientFrame {
        match self {
            Self::Append {
                ciphertext,
                delivery,
            } => match relay_delivery(*delivery, RelayLink::Open { quiet_and_live }) {
                RelayDelivery::StoreQuietly => ClientFrame::append_quiet(ciphertext),
                RelayDelivery::Live | RelayDelivery::Retire => ClientFrame::signal(ciphertext),
                RelayDelivery::Store | RelayDelivery::Wait => ClientFrame::append(ciphertext),
            },
            Self::Register(registration) => ClientFrame::register(registration, None),
            Self::Control(Control::Replace {
                expected_generation,
                new_generation,
                permanent_controller_public_key,
                capabilities,
            }) => ClientFrame::ReplaceCapabilities {
                expected_generation: *expected_generation,
                new_generation: *new_generation,
                permanent_controller_public_key: hex::encode(permanent_controller_public_key),
                capabilities: capabilities.iter().map(Capability::from).collect(),
            },
            Self::Control(Control::Revoke {
                expected_generation,
            }) => ClientFrame::RevokeGroup {
                expected_generation: *expected_generation,
            },
            Self::Submit {
                claimed_base_epoch,
                candidate,
            } => ClientFrame::coordinator_submit(*claimed_base_epoch, candidate),
            Self::FetchCoordinator => ClientFrame::CoordinatorFetch {
                after_sequence: coordinator_sequence,
            },
            Self::DepositWelcome {
                locator,
                welcome,
                readers,
            } => ClientFrame::deposit_welcome(locator, welcome, *readers),
        }
    }
}

/// A pending core outbound item addressed to a group relay, as routed.
#[derive(Clone, Debug, PartialEq)]
pub struct Pending {
    pub item_id: String,
    pub coordination_id: [u8; 32],
    pub action: Action,
    /// The core item's delivery; only appends use it.
    pub delivery: proto::OutboundDelivery,
}

impl Pending {
    /// The item as a group relay pending item, or `None` for any other kind.
    pub fn of(item_id: String, delivery: proto::OutboundDelivery, action: Action) -> Option<Self> {
        let coordination_id = match &action {
            Action::GroupAppend {
                coordination_id, ..
            }
            | Action::CoordinatorSubmit {
                coordination_id, ..
            }
            | Action::CoordinatorFetch {
                coordination_id, ..
            }
            | Action::WelcomeDeposit {
                coordination_id, ..
            } => *coordination_id,
            Action::GroupRegistration { registration, .. } => {
                registration.coordination_id.as_slice().try_into().ok()?
            }
            Action::GroupControl(control) => control.coordination_id.as_slice().try_into().ok()?,
            Action::Pairwise(_) | Action::WelcomeFetch { .. } | Action::InvitePublish { .. } => {
                return None;
            }
        };
        Some(Self {
            item_id,
            coordination_id,
            action,
            delivery,
        })
    }

    /// The effect this connection delivers for the item.
    fn effect(&self) -> Option<Effect> {
        let action = match &self.action {
            Action::GroupAppend { ciphertext, .. } => EffectAction::Append {
                ciphertext: ciphertext.clone(),
                delivery: self.delivery,
            },
            Action::GroupRegistration { registration, .. } => {
                EffectAction::Register(registration.clone())
            }
            Action::GroupControl(control) => EffectAction::Control(Control::of(control)?),
            Action::CoordinatorSubmit {
                claimed_base_epoch,
                candidate,
                ..
            } => EffectAction::Submit {
                claimed_base_epoch: *claimed_base_epoch,
                candidate: candidate.clone(),
            },
            Action::CoordinatorFetch { .. } => EffectAction::FetchCoordinator,
            Action::WelcomeDeposit {
                locator,
                welcome,
                readers,
                ..
            } => EffectAction::DepositWelcome {
                locator: *locator,
                welcome: welcome.clone(),
                readers: *readers,
            },
            _ => return None,
        };
        Some(Effect {
            id: self.item_id.clone(),
            action,
        })
    }
}

/// The groups and the pending group relay items of one core snapshot.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct View {
    pub groups: Vec<proto::GroupState>,
    pub pending: Vec<Pending>,
}

/// A connection to open. A replacement registration's connection confirms
/// the relay authorization only once a later snapshot names it as the group's
/// own connection.
#[derive(Clone, Debug, PartialEq)]
pub struct Opening {
    pub target: Target,
    pub confirms_authorization: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Plan {
    /// Connections to stop, including those reopened below for a new target.
    pub close: Vec<[u8; 32]>,
    pub open: Vec<Opening>,
    /// Connections that stay, with the group's current target. Each must
    /// confirm its relay authorization again on its next authentication.
    pub keep: Vec<Target>,
    /// Every pending effect, in core order, for each connection open after
    /// the plan, including connections with none.
    pub effects: BTreeMap<[u8; 32], Vec<Effect>>,
}

/// Plans the connections for `view`, given the targets of the connections
/// open now, keyed by coordination id.
pub fn plan(view: &View, open: &HashMap<[u8; 32], Target>) -> Plan {
    let mut result = Plan::default();
    let current = view.groups.iter().filter_map(Target::of);
    let former = view.groups.iter().flat_map(Target::former);
    let active: Vec<Target> = current.chain(former).collect();
    let wanted: BTreeSet<[u8; 32]> = active
        .iter()
        .map(|target| target.coordination_id)
        .chain(view.pending.iter().map(|item| item.coordination_id))
        .collect();
    let mut after: BTreeSet<[u8; 32]> = BTreeSet::new();
    for id in sorted(open.keys()) {
        if wanted.contains(&id) {
            after.insert(id);
        } else {
            result.close.push(id);
        }
    }
    for target in active {
        match open.get(&target.coordination_id) {
            Some(existing) if existing.same_endpoint(&target) => result.keep.push(target),
            existing => {
                if existing.is_some() {
                    result.close.push(target.coordination_id);
                }
                after.insert(target.coordination_id);
                result.open.push(Opening {
                    confirms_authorization: !target.is_former,
                    target,
                });
            }
        }
    }
    for item in &view.pending {
        if after.contains(&item.coordination_id) {
            continue;
        }
        if let Some(target) = replacement(item, &view.groups) {
            after.insert(target.coordination_id);
            result.open.push(Opening {
                target,
                confirms_authorization: false,
            });
        }
    }
    for id in after {
        let effects = view
            .pending
            .iter()
            .filter(|item| item.coordination_id == id)
            .filter_map(Pending::effect)
            .collect();
        result.effects.insert(id, effects);
    }
    result
}

/// A registration for a coordination id with no connection, signed over a
/// capability key of one of this device's groups, moves that group to a new
/// coordination id (and perhaps a new relay): the connection that registers
/// it authenticates with that key under the registration's capability id.
/// The new coordination id has a coordinator log of its own, read from the
/// start.
fn replacement(item: &Pending, groups: &[proto::GroupState]) -> Option<Target> {
    let Action::GroupRegistration {
        relay_url,
        registration,
    } = &item.action
    else {
        return None;
    };
    let (source, capability) = groups.iter().find_map(|group| {
        registration
            .capabilities
            .iter()
            .find(|capability| capability.public_key == group.capability_public_key)
            .map(|capability| (group, capability))
    })?;
    Some(Target {
        group_id: source.group_id.as_slice().try_into().ok()?,
        coordination_id: item.coordination_id,
        endpoint: endpoint(relay_url)?,
        relay_url: relay_url.clone(),
        capability_public_key: source.capability_public_key.clone(),
        capability_id: capability.capability_id.as_slice().try_into().ok()?,
        coordinator_sequence: 0,
        is_held: false,
        is_former: false,
    })
}

fn sorted<'a>(ids: impl Iterator<Item = &'a [u8; 32]>) -> Vec<[u8; 32]> {
    let mut ids: Vec<_> = ids.copied().collect();
    ids.sort_unstable();
    ids
}

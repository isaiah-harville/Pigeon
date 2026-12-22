// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! `pigeon_client::route` for the app, so it delivers each outbound item and
//! keeps or deletes each inbound relay copy by the same rules as the terminal
//! client and the SDK. The app's transports perform what these return.

use pigeon_client::route::{self, Action, Disposition, PairwiseLinks, Unroutable};
use pigeon_core::{
    wire_proto as proto, Error as CoreError, IdentityError, PolicyError, StorageError,
};

use crate::PigeonError;

/// What a transport does with one outbound item. Mirrors
/// [`pigeon_client::route::Action`].
#[derive(Debug, PartialEq, uniffi::Enum)]
pub enum OutboundRoute {
    Pairwise {
        recipient: Vec<u8>,
        payload: Vec<u8>,
        links: RoutedPairwiseLinks,
    },
    GroupAppend {
        coordination_id: Vec<u8>,
        ciphertext: Vec<u8>,
    },
    GroupRegistration {
        relay_url: String,
        registration: RoutedRegistration,
    },
    GroupControl {
        control: RoutedControl,
    },
    CoordinatorSubmit {
        coordination_id: Vec<u8>,
        claimed_base_epoch: u64,
        candidate: Vec<u8>,
    },
    CoordinatorFetch {
        coordination_id: Vec<u8>,
        group_id: Vec<u8>,
        from_epoch: u64,
        through_epoch: u64,
    },
    WelcomeDeposit {
        coordination_id: Vec<u8>,
        locator: Vec<u8>,
        welcome: Vec<u8>,
        readers: u32,
    },
    WelcomeFetch {
        relay_url: String,
        locator: Vec<u8>,
    },
    InvitePublish {
        relay_url: String,
        address: Vec<u8>,
        ciphertext: Vec<u8>,
    },
}

/// Mirrors [`pigeon_client::route::PairwiseLinks`].
#[derive(Debug, PartialEq, uniffi::Enum)]
pub enum RoutedPairwiseLinks {
    Relay { relay_url: Option<String> },
    RelayAndNearbyIfReachable { relay_url: Option<String> },
    NearbyOnly,
}

#[derive(Debug, PartialEq, uniffi::Record)]
pub struct RoutedCapability {
    pub capability_id: Vec<u8>,
    pub public_key: Vec<u8>,
    pub can_append: bool,
    pub can_read: bool,
    pub can_control: bool,
}

#[derive(Debug, PartialEq, uniffi::Record)]
pub struct RoutedRegistration {
    pub coordination_id: Vec<u8>,
    pub capabilities: Vec<RoutedCapability>,
    pub signature: Vec<u8>,
    pub authorization_generation: u64,
    pub permanent_controller_public_key: Vec<u8>,
}

/// `kind` is the raw `GroupRelayControlKind`, so a kind this build does not
/// name still reaches the host.
#[derive(Debug, PartialEq, uniffi::Record)]
pub struct RoutedControl {
    pub coordination_id: Vec<u8>,
    pub kind: i32,
    pub public_key: Vec<u8>,
    pub capabilities: Vec<RoutedCapability>,
    pub expected_generation: u64,
    pub new_generation: u64,
    pub permanent_controller_public_key: Vec<u8>,
}

/// Why no transport serves an outbound item. Mirrors
/// [`pigeon_client::route::Unroutable`]; the item stays pending in the core.
#[derive(Debug, PartialEq, uniffi::Error)]
pub enum RouteError {
    Kind,
    NoTransport,
    Destination,
    EmptyPayload,
    RelayUrl,
    Payload,
}

impl std::fmt::Display for RouteError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Kind => "unknown outbound kind",
            Self::NoTransport => "no transport carries this outbound kind",
            Self::Destination => "outbound destination has the wrong length",
            Self::EmptyPayload => "outbound payload is empty",
            Self::RelayUrl => "outbound relay URL is not usable for this kind",
            Self::Payload => "outbound payload is malformed",
        })
    }
}

impl std::error::Error for RouteError {}

/// Whether a transport may delete the relay copy of an inbound frame.
#[derive(Debug, PartialEq, uniffi::Enum)]
pub enum InboundDisposition {
    Consumed,
    Retry,
}

#[uniffi::export]
pub fn route_outbound_item(
    kind: i32,
    relay_url: String,
    destination: Vec<u8>,
    payload: Vec<u8>,
    local_only: bool,
) -> Result<OutboundRoute, RouteError> {
    let item = proto::OutboundItem {
        item_id: String::new(),
        kind,
        relay_url,
        destination,
        payload,
        local_only,
        ..Default::default()
    };
    route::route(&item)
        .map(OutboundRoute::from)
        .map_err(RouteError::from)
}

/// Whether a 1:1 frame the core refused with `error` may be deleted from the
/// relay. The FFI error already merged some core errors, so each variant is
/// judged as the core error it stands for.
#[uniffi::export]
pub fn pairwise_failure_disposition(error: PigeonError) -> InboundDisposition {
    let core = match error {
        PigeonError::InvalidKey => CoreError::InvalidKey,
        PigeonError::InvalidSignature => CoreError::InvalidSignature,
        PigeonError::MalformedBundle => CoreError::MalformedBundle,
        PigeonError::Entropy => CoreError::Entropy,
        PigeonError::Decryption => CoreError::Decryption,
        PigeonError::Serialization => CoreError::Serialization,
        PigeonError::ResourceLimit => CoreError::ResourceLimit("ffi"),
        PigeonError::ClientFull => CoreError::ClientFull("ffi"),
        PigeonError::GroupBusy => CoreError::GroupBusy("ffi"),
        PigeonError::UnsupportedVersion => CoreError::UnsupportedVersion {
            kind: "ffi",
            version: 0,
        },
        PigeonError::Persistence => CoreError::Persistence(StorageError::Unavailable),
        PigeonError::Identity => CoreError::Identity(IdentityError::Unavailable),
        PigeonError::GroupPolicy => CoreError::GroupPolicy(PolicyError::Unauthorized),
        PigeonError::Mls => CoreError::Mls("ffi"),
        PigeonError::LegacyContactCard => CoreError::LegacyContactCard,
    };
    match route::failure_disposition(&core) {
        Disposition::Consumed => InboundDisposition::Consumed,
        Disposition::Retry => InboundDisposition::Retry,
    }
}

impl From<PairwiseLinks> for RoutedPairwiseLinks {
    fn from(links: PairwiseLinks) -> Self {
        match links {
            PairwiseLinks::Relay { relay_url } => Self::Relay { relay_url },
            PairwiseLinks::RelayAndNearbyIfReachable { relay_url } => {
                Self::RelayAndNearbyIfReachable { relay_url }
            }
            PairwiseLinks::NearbyOnly => Self::NearbyOnly,
        }
    }
}

impl From<Action> for OutboundRoute {
    fn from(action: Action) -> Self {
        match action {
            Action::Pairwise(pairwise) => Self::Pairwise {
                recipient: pairwise.recipient.to_vec(),
                payload: pairwise.payload,
                links: pairwise.links.into(),
            },
            Action::GroupAppend {
                coordination_id,
                ciphertext,
            } => Self::GroupAppend {
                coordination_id: coordination_id.to_vec(),
                ciphertext,
            },
            Action::GroupRegistration {
                relay_url,
                registration,
            } => Self::GroupRegistration {
                relay_url,
                registration: RoutedRegistration {
                    coordination_id: registration.coordination_id,
                    capabilities: capabilities(registration.capabilities),
                    signature: registration.signature,
                    authorization_generation: registration.authorization_generation,
                    permanent_controller_public_key: registration.permanent_controller_public_key,
                },
            },
            Action::GroupControl(control) => Self::GroupControl {
                control: RoutedControl {
                    coordination_id: control.coordination_id,
                    kind: control.kind,
                    public_key: control.public_key,
                    capabilities: capabilities(control.capabilities),
                    expected_generation: control.expected_generation,
                    new_generation: control.new_generation,
                    permanent_controller_public_key: control.permanent_controller_public_key,
                },
            },
            Action::CoordinatorSubmit {
                coordination_id,
                claimed_base_epoch,
                candidate,
            } => Self::CoordinatorSubmit {
                coordination_id: coordination_id.to_vec(),
                claimed_base_epoch,
                candidate,
            },
            Action::CoordinatorFetch {
                coordination_id,
                group_id,
                from_epoch,
                through_epoch,
            } => Self::CoordinatorFetch {
                coordination_id: coordination_id.to_vec(),
                group_id: group_id.to_vec(),
                from_epoch,
                through_epoch,
            },
            Action::WelcomeDeposit {
                coordination_id,
                locator,
                welcome,
                readers,
            } => Self::WelcomeDeposit {
                coordination_id: coordination_id.to_vec(),
                locator: locator.to_vec(),
                welcome,
                readers,
            },
            Action::WelcomeFetch { relay_url, locator } => Self::WelcomeFetch {
                relay_url,
                locator: locator.to_vec(),
            },
            Action::InvitePublish {
                relay_url,
                address,
                ciphertext,
            } => Self::InvitePublish {
                relay_url,
                address: address.to_vec(),
                ciphertext,
            },
        }
    }
}

fn capabilities(capabilities: Vec<proto::GroupRelayCapability>) -> Vec<RoutedCapability> {
    capabilities
        .into_iter()
        .map(|capability| RoutedCapability {
            capability_id: capability.capability_id,
            public_key: capability.public_key,
            can_append: capability.can_append,
            can_read: capability.can_read,
            can_control: capability.can_control,
        })
        .collect()
}

impl From<Unroutable> for RouteError {
    fn from(reason: Unroutable) -> Self {
        match reason {
            Unroutable::Kind(_) => Self::Kind,
            Unroutable::NoTransport(_) => Self::NoTransport,
            Unroutable::Destination { .. } => Self::Destination,
            Unroutable::EmptyPayload => Self::EmptyPayload,
            Unroutable::RelayUrl => Self::RelayUrl,
            Unroutable::Payload(_) => Self::Payload,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pigeon_core::{SIGNATURE_BYTES, SIGNING_PUBLIC_KEY_BYTES};
    use prost::Message;

    const ID: [u8; 32] = [2; 32];

    fn capability() -> proto::GroupRelayCapability {
        proto::GroupRelayCapability {
            capability_id: vec![6; 32],
            public_key: vec![1; SIGNING_PUBLIC_KEY_BYTES],
            can_append: true,
            can_read: true,
            can_control: false,
        }
    }

    fn routed(kind: proto::OutboundKind, payload: Vec<u8>) -> Result<OutboundRoute, RouteError> {
        route_outbound_item(
            kind as i32,
            "https://relay.example".into(),
            ID.to_vec(),
            payload,
            false,
        )
    }

    #[test]
    fn a_registration_reaches_the_app_field_by_field() {
        let registration = proto::GroupRelayRegistration {
            version: 2,
            coordination_id: ID.to_vec(),
            capabilities: vec![capability()],
            signature: vec![3; SIGNATURE_BYTES],
            authorization_generation: 9,
            permanent_controller_public_key: vec![1; SIGNING_PUBLIC_KEY_BYTES],
        };
        assert_eq!(
            routed(
                proto::OutboundKind::GroupRelayRegistration,
                registration.encode_to_vec()
            ),
            Ok(OutboundRoute::GroupRegistration {
                relay_url: "https://relay.example".into(),
                registration: RoutedRegistration {
                    coordination_id: ID.to_vec(),
                    capabilities: vec![RoutedCapability {
                        capability_id: vec![6; 32],
                        public_key: vec![1; SIGNING_PUBLIC_KEY_BYTES],
                        can_append: true,
                        can_read: true,
                        can_control: false,
                    }],
                    signature: vec![3; SIGNATURE_BYTES],
                    authorization_generation: 9,
                    permanent_controller_public_key: vec![1; SIGNING_PUBLIC_KEY_BYTES],
                },
            })
        );
    }

    #[test]
    fn a_control_keeps_a_kind_this_build_does_not_name() {
        let control = proto::GroupRelayControl {
            version: 2,
            coordination_id: ID.to_vec(),
            kind: 77,
            permanent_controller_public_key: vec![1; SIGNING_PUBLIC_KEY_BYTES],
            ..Default::default()
        };
        let Ok(OutboundRoute::GroupControl { control }) = routed(
            proto::OutboundKind::GroupRelayControl,
            control.encode_to_vec(),
        ) else {
            panic!("a well-formed control routes to the group relay");
        };
        assert_eq!(control.kind, 77);
        assert!(control.capabilities.is_empty());
    }

    #[test]
    fn an_unroutable_item_says_why() {
        assert_eq!(
            route_outbound_item(99, String::new(), ID.to_vec(), vec![1], false),
            Err(RouteError::Kind)
        );
        assert_eq!(
            routed(proto::OutboundKind::GroupWelcome, vec![1]),
            Err(RouteError::NoTransport)
        );
        assert_eq!(
            routed(proto::OutboundKind::GroupMessage, Vec::new()),
            Err(RouteError::EmptyPayload)
        );
        assert_eq!(
            routed(proto::OutboundKind::GroupWelcomeDrop, vec![0xFF]),
            Err(RouteError::Payload)
        );
    }

    #[test]
    fn a_refused_one_to_one_frame_keeps_the_disposition_of_the_core_error_behind_it() {
        for error in [
            CoreError::InvalidKey,
            CoreError::InvalidSignature,
            CoreError::MalformedBundle,
            CoreError::Decryption,
            CoreError::LegacyContactCard,
            CoreError::ResourceLimit("inbox"),
            CoreError::UnsupportedVersion {
                kind: "envelope",
                version: 9,
            },
            CoreError::UnsupportedCiphersuite(1),
            CoreError::ClientFull("effects"),
            CoreError::GroupBusy("group mutation"),
            CoreError::Entropy,
            CoreError::Serialization,
            CoreError::Persistence(StorageError::Unavailable),
            CoreError::Identity(IdentityError::SigningFailed),
            CoreError::GroupPolicy(PolicyError::Unauthorized),
            CoreError::Mls("merge"),
        ] {
            let expected = match route::failure_disposition(&error) {
                Disposition::Consumed => InboundDisposition::Consumed,
                Disposition::Retry => InboundDisposition::Retry,
            };
            let description = format!("{error:?}");
            assert_eq!(
                pairwise_failure_disposition(PigeonError::from(error)),
                expected,
                "{description}"
            );
        }
    }
}

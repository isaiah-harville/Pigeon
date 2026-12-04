// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

use pigeon_core::{wire_proto as proto, SigningPublicKey, SIGNING_PUBLIC_KEY_BYTES};
use prost::Message;

use super::group;
use super::{Action, Pairwise, PairwiseLinks, Unroutable};
use crate::card;

/// Maps one core outbound item to the action that delivers it.
///
/// Checks run in a fixed order, so one malformed item always gets one answer:
/// the kind, then the destination, then the payload, then the relay URL, then
/// the payload's own fields. `local_only` matters only to 1:1 items; the core
/// sets it on no other kind.
pub fn route(item: &proto::OutboundItem) -> Result<Action, Unroutable> {
    use proto::OutboundKind as Kind;
    let kind = Kind::try_from(item.kind).map_err(|_| Unroutable::Kind(item.kind))?;
    match kind {
        Kind::Unspecified => Err(Unroutable::Kind(item.kind)),
        Kind::Pairwise => pairwise(item).map(Action::Pairwise),
        Kind::GroupMessage => {
            let coordination_id = destination32(item)?;
            Ok(Action::GroupAppend {
                coordination_id,
                ciphertext: payload(item)?.to_vec(),
            })
        }
        Kind::GroupRelayRegistration => {
            let coordination_id = destination32(item)?;
            group::registration(coordination_id, &item.relay_url, payload(item)?)
        }
        Kind::GroupRelayControl => {
            let coordination_id = destination32(item)?;
            group::control(coordination_id, payload(item)?)
        }
        Kind::GroupCoordinator => {
            let coordination_id = destination32(item)?;
            group::coordinator(coordination_id, payload(item)?)
        }
        Kind::GroupWelcomeDrop => {
            let coordination_id = destination32(item)?;
            group::welcome_deposit(coordination_id, payload(item)?)
        }
        Kind::GroupWelcomeFetch => {
            let locator = destination32(item)?;
            Ok(Action::WelcomeFetch {
                relay_url: tls_relay_url(item)?,
                locator,
            })
        }
        Kind::GroupInviteRequest | Kind::GroupInviteReply | Kind::GroupInviteMaterial => {
            let key = SigningPublicKey::from_bytes(&item.destination).map_err(|_| {
                Unroutable::Destination {
                    expected: SIGNING_PUBLIC_KEY_BYTES,
                    actual: item.destination.len(),
                }
            })?;
            let ciphertext = payload(item)?.to_vec();
            Ok(Action::InvitePublish {
                relay_url: tls_relay_url(item)?,
                address: pigeon_core::mailbox_address(&key),
                ciphertext,
            })
        }
        Kind::GroupJoinRequest
        | Kind::GroupJoinMaterial
        | Kind::GroupWelcome
        | Kind::GroupLeaveProposal
        | Kind::Mesh => Err(Unroutable::NoTransport(kind)),
    }
}

fn pairwise(item: &proto::OutboundItem) -> Result<Pairwise, Unroutable> {
    let recipient = destination32(item)?;
    let payload = payload(item)?.to_vec();
    let links = if item.local_only {
        PairwiseLinks::NearbyOnly
    } else {
        let relay_url = card::is_valid_relay_url(&item.relay_url).then(|| item.relay_url.clone());
        match (relay_url, opens_chat(&payload)) {
            (Some(relay_url), false) => PairwiseLinks::Relay { relay_url },
            (Some(relay_url), true) => PairwiseLinks::RelayAndNearbyIfReachable { relay_url },
            (None, true) => PairwiseLinks::NearbyIfReachable,
            (None, false) => return Err(Unroutable::RelayUrl),
        }
    };
    Ok(Pairwise {
        recipient,
        payload,
        links,
    })
}

/// A KeyPackage or Welcome opens a 1:1 chat. The core addresses it to the
/// relay, so a chat the host reaches only over nearby links needs it there too.
fn opens_chat(payload: &[u8]) -> bool {
    use proto::pairwise_envelope::Body;
    matches!(
        proto::PairwiseEnvelope::decode(payload).map(|envelope| envelope.body),
        Ok(Some(Body::KeyPackage(_) | Body::Welcome(_)))
    )
}

fn destination32(item: &proto::OutboundItem) -> Result<[u8; 32], Unroutable> {
    item.destination
        .as_slice()
        .try_into()
        .map_err(|_| Unroutable::Destination {
            expected: 32,
            actual: item.destination.len(),
        })
}

fn payload(item: &proto::OutboundItem) -> Result<&[u8], Unroutable> {
    if item.payload.is_empty() {
        Err(Unroutable::EmptyPayload)
    } else {
        Ok(&item.payload)
    }
}

/// Group and invite relay URLs come from peer-supplied group state and invite
/// links, so they must use TLS: `https://` or `wss://`, with a host and no
/// credentials or fragment. Matches the app's `GroupRelayEndpoint`.
fn tls_relay_url(item: &proto::OutboundItem) -> Result<String, Unroutable> {
    let url = item.relay_url.as_str();
    let (scheme, rest) = url.split_once("://").ok_or(Unroutable::RelayUrl)?;
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let tls = matches!(scheme.to_ascii_lowercase().as_str(), "https" | "wss");
    if tls
        && !authority.is_empty()
        && !authority.starts_with(':')
        && !authority.contains('@')
        && !url.contains('#')
        && !url.chars().any(char::is_whitespace)
    {
        Ok(item.relay_url.clone())
    } else {
        Err(Unroutable::RelayUrl)
    }
}

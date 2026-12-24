//! One Welcome per commit, deposited once on the group relay as a Welcome
//! drop (ADR 0005). Each member the commit adds then gets a small locator
//! notice: in its chat when it is a contact, or sealed to its invite reply
//! inbox when it joined through an invite. The member fetches the drop by
//! locator and joins only if the bytes hash to what the notice names.

use prost::Message;
use sha2::{Digest, Sha256};

use super::PigeonClient;
use super::checkpoint::find_stored_group;
use super::group_invite::invite_welcome_item;
use super::limits::available_effect_bytes;
use crate::Error;
use crate::client::{ClientOutput, OutboundItem};
use crate::group::{GroupApplication, PigeonGroupPolicy};
use crate::identity::{IdentityPurpose, SecureIdentity, is_relay_url};
use crate::storage::StateStore;
use crate::wire::{MAX_GROUP_MEMBERS, decode_bounded, proto};

const WELCOME_DROP_DOMAIN: &[u8] = b"pigeon/welcome-drop/v1";
const WELCOME_LOCATOR_VERSION: u32 = 1;
const WELCOME_DROP_VERSION: u32 = 1;
const MAX_WELCOME_LOCATOR_BYTES: usize = 4 * 1024;

/// Welcome drops this client may be waiting to fetch.
const MAX_WELCOME_FETCHES: usize = 64;

/// Bounds the bytes a drop item adds around its Welcome: the item id, relay
/// URL, coordination id, locator, and protobuf framing.
const DROP_ITEM_FRAMING_BYTES: usize = 4 * 1024;

/// Bounds the bytes one queued notice takes once it is encrypted for its
/// member, in a chat or an invite reply inbox.
const NOTICE_ITEM_BYTES: usize = 12 * 1024;

/// The pending effect bytes the drop of a `welcome_bytes` Welcome takes.
pub(super) fn welcome_drop_bytes(welcome_bytes: usize) -> usize {
    welcome_bytes + DROP_ITEM_FRAMING_BYTES
}

fn welcome_hash(welcome: &[u8]) -> [u8; 32] {
    let mut hash = Sha256::new();
    hash.update(WELCOME_DROP_DOMAIN);
    hash.update(welcome);
    hash.finalize().into()
}

/// Keeps `welcome` until it is deposited and every member in `destinations`
/// has been sent its notice. `via` names, for each destination, the member who
/// asked for it, or nothing. Returns the item ids those effects will carry.
pub(super) fn keep_group_welcome(
    candidate: &mut proto::ClientCheckpoint,
    group_id: &[u8],
    relay_url: &str,
    welcome: Vec<u8>,
    destinations: &[Vec<u8>],
    via: &[Vec<u8>],
    item_prefix: &str,
) -> Result<Vec<String>, Error> {
    if destinations.is_empty() {
        return Ok(Vec::new());
    }
    let mut locator = [0_u8; 32];
    getrandom::getrandom(&mut locator).map_err(|_| Error::Entropy)?;
    let notice = proto::GroupWelcomeLocator {
        version: WELCOME_LOCATOR_VERSION,
        relay_url: relay_url.to_owned(),
        locator: locator.to_vec(),
        welcome_hash: welcome_hash(&welcome).to_vec(),
    }
    .encode_to_vec();
    let copies: Vec<_> = destinations
        .iter()
        .enumerate()
        .map(|(index, destination)| proto::PendingWelcomeCopy {
            item_id: format!("{item_prefix}:{index}"),
            destination: destination.clone(),
            via_identity: via.get(index).cloned().unwrap_or_default(),
        })
        .collect();
    let drop_item_id = format!("{item_prefix}:drop");
    let item_ids = std::iter::once(drop_item_id.clone())
        .chain(copies.iter().map(|copy| copy.item_id.clone()))
        .collect();
    candidate
        .pending_group_welcomes
        .push(proto::PendingGroupWelcome {
            group_id: group_id.to_vec(),
            relay_url: relay_url.to_owned(),
            welcome,
            copies,
            drop_item_id,
            notice,
        });
    Ok(item_ids)
}

impl<S: StateStore, I: SecureIdentity> PigeonClient<S, I> {
    /// Queues each kept Welcome's deposit once it fits the pending effect budget,
    /// then, once the host has acknowledged the deposit, the notices that fit.
    /// Runs at the end of every transaction, so a relaunch resumes where the last
    /// one stopped.
    pub(super) fn stage_send_group_welcomes(
        &self,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
    ) -> Result<(), Error> {
        let mut available = available_effect_bytes(candidate, output);
        for index in 0..candidate.pending_group_welcomes.len() {
            let kept = &candidate.pending_group_welcomes[index];
            if !kept.welcome.is_empty() {
                let drop_bytes = welcome_drop_bytes(kept.welcome.len());
                if drop_bytes > available {
                    continue;
                }
                let Ok(stored) = find_stored_group(candidate, &kept.group_id) else {
                    let kept = &mut candidate.pending_group_welcomes[index];
                    kept.welcome.clear();
                    kept.copies.clear();
                    continue;
                };
                let policy = PigeonGroupPolicy::decode(&stored.policy)?;
                let kept = &mut candidate.pending_group_welcomes[index];
                let notice = parse_notice(&kept.notice)?;
                output.outbound.push(OutboundItem {
                    inner: proto::OutboundItem {
                        item_id: kept.drop_item_id.clone(),
                        kind: proto::OutboundKind::GroupWelcomeDrop as i32,
                        relay_url: kept.relay_url.clone(),
                        destination: policy.coordination_id().to_vec(),
                        payload: proto::GroupWelcomeDrop {
                            version: WELCOME_DROP_VERSION,
                            locator: notice.locator,
                            welcome: std::mem::take(&mut kept.welcome),
                            readers: kept.copies.len() as u32,
                        }
                        .encode_to_vec(),
                        ..Default::default()
                    },
                });
                available -= drop_bytes;
                continue;
            }
            if is_pending(candidate, output, &kept.drop_item_id) {
                continue;
            }
            let fitting = kept.copies.len().min(available / NOTICE_ITEM_BYTES);
            available -= fitting * NOTICE_ITEM_BYTES;
            let copies: Vec<_> = candidate.pending_group_welcomes[index]
                .copies
                .drain(..fitting)
                .collect();
            let kept = candidate.pending_group_welcomes[index].clone();
            if self.stage_welcome_in_replaced_group(&kept, &copies, candidate, output)? {
                continue;
            }
            for copy in copies {
                if self.stage_welcome_through_member(&kept, &copy, candidate, output)? {
                    continue;
                }
                let item = match invite_welcome_item(
                    candidate,
                    &kept.group_id,
                    &copy.destination,
                    &kept.notice,
                    &copy.item_id,
                )? {
                    Some(item) => item,
                    None => OutboundItem {
                        inner: proto::OutboundItem {
                            item_id: copy.item_id,
                            kind: proto::OutboundKind::GroupWelcome as i32,
                            relay_url: kept.relay_url.clone(),
                            destination: copy.destination,
                            payload: kept.notice.clone(),
                            ..Default::default()
                        },
                    },
                };
                output.outbound.push(item);
            }
        }
        candidate
            .pending_group_welcomes
            .retain(|kept| !kept.welcome.is_empty() || !kept.copies.is_empty());
        Ok(())
    }

    /// Sends a device's notice through the member who asked for it. The device
    /// answered them, and may not know this client. A group that cannot be written to
    /// now keeps the copy for later.
    fn stage_welcome_through_member(
        &self,
        kept: &proto::PendingGroupWelcome,
        copy: &proto::PendingWelcomeCopy,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
    ) -> Result<bool, Error> {
        if copy.via_identity.is_empty() {
            return Ok(false);
        }
        let sent = self.queue_group_application(
            &copy.item_id,
            &kept.group_id,
            GroupApplication::DeviceWelcome(proto::GroupDeviceWelcome {
                recipient_identity: copy.via_identity.clone(),
                member_identity: copy.destination.clone(),
                notice: kept.notice.clone(),
            }),
            proto::OutboundDelivery::Quiet,
            candidate,
            output,
        );
        let local = self.identity.ensure_public_key(IdentityPurpose::Root)?;
        let can_write_later = find_stored_group(candidate, &kept.group_id)
            .and_then(|stored| Ok(PigeonGroupPolicy::decode(&stored.policy)?))
            .is_ok_and(|policy| !policy.dissolved() && policy.members().contains(&local));
        let waits = candidate
            .pending_group_welcomes
            .iter_mut()
            .find(|waiting| waiting.drop_item_id == kept.drop_item_id);
        if sent.is_err()
            && can_write_later
            && let Some(waiting) = waits
        {
            waiting.copies.push(copy.clone());
        }
        Ok(true)
    }
}

fn is_pending(candidate: &proto::ClientCheckpoint, output: &ClientOutput, item_id: &str) -> bool {
    candidate
        .pending_outbound
        .iter()
        .chain(output.outbound.iter().map(|item| &item.inner))
        .any(|item| item.item_id == item_id)
}

pub(super) fn keeps_welcome_for(candidate: &proto::ClientCheckpoint, group_id: &[u8]) -> bool {
    candidate
        .pending_group_welcomes
        .iter()
        .any(|kept| kept.group_id == group_id)
}

fn parse_notice(bytes: &[u8]) -> Result<proto::GroupWelcomeLocator, Error> {
    let notice: proto::GroupWelcomeLocator = decode_bounded(
        bytes,
        MAX_WELCOME_LOCATOR_BYTES,
        Error::ResourceLimit("welcome locator bytes"),
        Error::MalformedBundle,
    )?;
    if notice.version != WELCOME_LOCATOR_VERSION
        || notice.locator.len() != 32
        || notice.welcome_hash.len() != 32
        || !is_relay_url(&notice.relay_url)
    {
        return Err(Error::MalformedBundle);
    }
    Ok(notice)
}

/// Queues the fetch of the Welcome drop a notice names, once: a repeated
/// notice for a drop already being fetched adds nothing. An invite joiner
/// passes its ticket's relay, the only relay its drop can be on. The notice's
/// sender picks the relay, so past [`MAX_WELCOME_FETCHES`] the oldest fetch
/// gives up its place: one that has waited that long is on a relay that does
/// not answer.
pub(super) fn stage_fetch_welcome(
    command_id: &str,
    notice: &[u8],
    expected_relay_url: Option<&str>,
    notified_by: &[u8],
    candidate: &mut proto::ClientCheckpoint,
    output: &mut ClientOutput,
) -> Result<(), Error> {
    let parsed = parse_notice(notice)?;
    if expected_relay_url.is_some_and(|expected| expected != parsed.relay_url) {
        return Err(Error::InvalidSignature);
    }
    let fetching = candidate
        .pending_outbound
        .iter()
        .chain(output.outbound.iter().map(|item| &item.inner))
        .any(|item| {
            item.kind == proto::OutboundKind::GroupWelcomeFetch as i32
                && item.destination == parsed.locator
        });
    if fetching {
        return Ok(());
    }
    let mut fetches = candidate
        .pending_outbound
        .iter()
        .enumerate()
        .filter(|(_, item)| item.kind == proto::OutboundKind::GroupWelcomeFetch as i32)
        .map(|(index, _)| index);
    if let Some(oldest) = fetches.next()
        && fetches.count() + 1 >= MAX_WELCOME_FETCHES
    {
        candidate.pending_outbound.remove(oldest);
    }
    output.outbound.push(OutboundItem {
        inner: proto::OutboundItem {
            item_id: format!("{command_id}:welcome-fetch"),
            kind: proto::OutboundKind::GroupWelcomeFetch as i32,
            relay_url: parsed.relay_url,
            destination: parsed.locator,
            payload: notice.to_vec(),
            notified_by: notified_by.to_vec(),
            ..Default::default()
        },
    });
    Ok(())
}

/// Takes the pending fetch whose notice names `welcome`'s hash. A Welcome no
/// fetch names, including one whose bytes a relay altered, is refused. Returns
/// the member id of the contact who sent the notice, or empty.
pub(super) fn take_fetched_welcome(
    candidate: &mut proto::ClientCheckpoint,
    welcome: &[u8],
) -> Result<Vec<u8>, Error> {
    let hash = welcome_hash(welcome);
    let index = candidate
        .pending_outbound
        .iter()
        .position(|item| {
            item.kind == proto::OutboundKind::GroupWelcomeFetch as i32
                && parse_notice(&item.payload)
                    .is_ok_and(|notice| notice.welcome_hash.as_slice() == hash)
        })
        .ok_or(Error::InvalidSignature)?;
    Ok(candidate.pending_outbound.remove(index).notified_by)
}

/// Checks a kept Welcome from a checkpoint.
pub(super) fn is_valid_kept_welcome(kept: &proto::PendingGroupWelcome) -> bool {
    kept.group_id.len() == 32
        && kept.welcome.len() <= crate::wire::MAX_MLS_OBJECT_BYTES
        && !kept.drop_item_id.is_empty()
        && kept.drop_item_id.len() <= crate::wire::MAX_STABLE_ID_BYTES
        && parse_notice(&kept.notice).is_ok()
        && kept.copies.len() < MAX_GROUP_MEMBERS
        && kept.copies.iter().all(|copy| {
            !copy.item_id.is_empty()
                && copy.item_id.len() <= crate::wire::MAX_STABLE_ID_BYTES
                && copy.destination.len() == crate::wire::IDENTITY_KEY_BYTES
                && matches!(copy.via_identity.len(), 0 | crate::wire::IDENTITY_KEY_BYTES)
        })
}

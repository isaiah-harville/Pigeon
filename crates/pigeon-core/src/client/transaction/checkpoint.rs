use super::group_devices::still_members;
use crate::Error;
use crate::group::{
    ChainPlace, CoordinatorChain, GroupEngine, GroupId, PigeonGroupPolicy, PolicyError,
};
use crate::identity::SigningPublicKey;
use crate::storage::{MlsScope, TransactionalOpenMlsStorage};
use crate::wire::{MAX_PENDING_OUTBOUND_ENTRIES, proto};

pub(super) fn encode_message_id(bytes: &[u8; 16]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut output = String::with_capacity(32);
    for byte in bytes {
        output.push(HEX[(byte >> 4) as usize] as char);
        output.push(HEX[(byte & 0x0f) as usize] as char);
    }
    output
}

pub(super) fn decode_message_id(encoded: &str) -> Result<crate::GroupMessageId, Error> {
    if encoded.len() != 32 {
        return Err(Error::MalformedBundle);
    }
    let mut bytes = [0_u8; 16];
    for (index, byte) in bytes.iter_mut().enumerate() {
        let offset = index * 2;
        *byte = (hex_nibble(encoded.as_bytes()[offset])? << 4)
            | hex_nibble(encoded.as_bytes()[offset + 1])?;
    }
    Ok(crate::GroupMessageId::from_bytes(bytes))
}

fn hex_nibble(byte: u8) -> Result<u8, Error> {
    match byte {
        b'0'..=b'9' => Ok(byte - b'0'),
        b'a'..=b'f' => Ok(byte - b'a' + 10),
        _ => Err(Error::MalformedBundle),
    }
}

/// Opens the MLS state in `scope` for a change that [`save_mls`] writes back.
pub(super) fn open_mls(
    candidate: &proto::ClientCheckpoint,
    scope: MlsScope,
) -> Result<TransactionalOpenMlsStorage, Error> {
    TransactionalOpenMlsStorage::open(&candidate.mls_states, scope)
}

pub(super) fn save_mls(
    candidate: &mut proto::ClientCheckpoint,
    storage: &TransactionalOpenMlsStorage,
) -> Result<(), Error> {
    storage.save(&mut candidate.mls_states)
}

pub(super) fn stored_group(engine: &GroupEngine) -> proto::StoredGroup {
    stored_group_at(engine, None)
}

/// The group as a member stores it who joins at `place` in its order.
pub(super) fn stored_group_at(
    engine: &GroupEngine,
    place: Option<ChainPlace>,
) -> proto::StoredGroup {
    let policy = engine.policy();
    let (id, key) = (policy.coordination_id(), policy.coordinator_public_key());
    let chain = match place {
        Some(place) => CoordinatorChain::starting_at(id, key, place),
        None => CoordinatorChain::new(id, key),
    };
    proto::StoredGroup {
        group_id: engine.group_id().as_bytes().to_vec(),
        owner_identity: policy.owner().to_vec(),
        name: policy.name().to_owned(),
        relay_url: policy.relay_url().to_owned(),
        mesh_enabled: policy.mesh_enabled(),
        epoch: engine.epoch(),
        policy_revision: policy.revision(),
        policy: policy.encode(),
        coordinator_chain: chain.encode(),
        ..Default::default()
    }
}

/// Keeps what this client knew of the group beside the state that a commit replaced.
pub(super) fn carry_over(
    before: &proto::StoredGroup,
    policy: &PigeonGroupPolicy,
    after: &mut proto::StoredGroup,
) {
    after.former_mailboxes.clone_from(&before.former_mailboxes);
    after.shown_member_ids = still_members(&before.shown_member_ids, policy);
    after.reading_member_ids = still_members(&before.reading_member_ids, policy);
    after.upgrade.clone_from(&before.upgrade);
    after.upgraded_from.clone_from(&before.upgraded_from);
    after
        .admins_to_promote
        .clone_from(&before.admins_to_promote);
}

pub(super) fn stored_chain(
    stored: &proto::StoredGroup,
    policy: &PigeonGroupPolicy,
) -> Result<CoordinatorChain, Error> {
    CoordinatorChain::decode(
        &stored.coordinator_chain,
        policy.coordination_id(),
        policy.coordinator_public_key(),
    )
    .map_err(|_| Error::InvalidSignature)
}

/// Records the KeyPackages a commit consumed, so their join material is not
/// accepted again, keeping only the most recent entries.
pub(super) fn consume_key_packages(
    candidate: &mut proto::ClientCheckpoint,
    hashes: impl IntoIterator<Item = [u8; 32]>,
) {
    candidate
        .consumed_key_package_hashes
        .extend(hashes.into_iter().map(|hash| hash.to_vec()));
    let overflow = candidate
        .consumed_key_package_hashes
        .len()
        .saturating_sub(MAX_PENDING_OUTBOUND_ENTRIES);
    candidate.consumed_key_package_hashes.drain(..overflow);
}

pub(super) fn find_stored_group(
    candidate: &proto::ClientCheckpoint,
    group_id: &[u8],
) -> Result<proto::StoredGroup, Error> {
    candidate
        .groups
        .iter()
        .find(|group| group.group_id == group_id)
        .cloned()
        .ok_or(Error::InvalidKey)
}

/// Like [`find_stored_group`], for sending to the group or changing it. One that
/// upgraded to a new group is closed.
pub(super) fn find_open_group(
    candidate: &proto::ClientCheckpoint,
    group_id: &[u8],
) -> Result<proto::StoredGroup, Error> {
    let stored = find_stored_group(candidate, group_id)?;
    if stored.held_commit.is_some() {
        return Err(Error::GroupHeld);
    }
    if super::group_upgrade::has_upgraded(&stored) {
        return Err(PolicyError::Terminal.into());
    }
    Ok(stored)
}

/// `acknowledger` is a member's root key or, in a group of persons, a person id.
pub(super) fn apply_delivery_acknowledgement(
    candidate: &mut proto::ClientCheckpoint,
    group_id: GroupId,
    acknowledger: &[u8],
    original_sender: SigningPublicKey,
    message_id: crate::GroupMessageId,
) -> Result<Option<(proto::GroupDeliveryState, u32, u32)>, Error> {
    let ledger = candidate
        .delivery_ledgers
        .iter_mut()
        .find(|ledger| {
            ledger.group_id.as_slice() == group_id.as_bytes()
                && ledger.message_id.as_slice() == message_id.as_bytes()
        })
        .ok_or(Error::InvalidKey)?;
    if ledger.original_sender_identity.as_slice() != original_sender
        || !ledger
            .intended_identities
            .iter()
            .any(|identity| identity.as_slice() == acknowledger)
        || ledger.terminal_state != proto::GroupDeliveryState::Unspecified as i32
    {
        return Err(Error::InvalidSignature);
    }
    if ledger
        .acknowledged_identities
        .iter()
        .any(|identity| identity.as_slice() == acknowledger)
    {
        return Ok(None);
    }
    ledger.acknowledged_identities.push(acknowledger.to_vec());
    let delivered =
        u32::try_from(ledger.acknowledged_identities.len()).map_err(|_| Error::Serialization)?;
    let intended =
        u32::try_from(ledger.intended_identities.len()).map_err(|_| Error::Serialization)?;
    let state = if delivered == intended {
        proto::GroupDeliveryState::Delivered
    } else {
        proto::GroupDeliveryState::DeliveredTo
    };
    Ok(Some((state, delivered, intended)))
}

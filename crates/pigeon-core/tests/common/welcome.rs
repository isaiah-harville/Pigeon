//! The group relay's part in delivering a Welcome: it stores the admin's drop
//! and hands it to whoever names the locator.

use pigeon_core::{ClientCommand, ClientOutput, SigningPublicKey, StateStore, wire_proto};
use prost::Message;

use super::{TestClient, outbound, snapshot};

/// The admin's pending Welcome drops, decoded.
pub fn pending_drops<S: StateStore>(
    admin: &TestClient<S>,
) -> Vec<(wire_proto::OutboundItem, wire_proto::GroupWelcomeDrop)> {
    snapshot(admin)
        .pending_outbound
        .into_iter()
        .filter(|item| item.kind == wire_proto::OutboundKind::GroupWelcomeDrop as i32)
        .map(|item| {
            let drop = wire_proto::GroupWelcomeDrop::decode(item.payload.as_slice()).unwrap();
            (item, drop)
        })
        .collect()
}

/// Stores the admin's one pending Welcome drop and acknowledges it, as the
/// relay and host do. Returns the Welcome and the notices the deposit
/// released.
pub fn deposit_welcome<S: StateStore>(
    admin: &mut TestClient<S>,
    label: &str,
) -> (Vec<u8>, Vec<wire_proto::OutboundItem>) {
    let mut drops = pending_drops(admin);
    assert_eq!(drops.len(), 1, "one Welcome drop pending");
    let (item, drop) = drops.remove(0);
    let released = admin
        .execute(ClientCommand::acknowledge_effects(label, vec![item.item_id], Vec::new()).unwrap())
        .unwrap();
    (drop.welcome, outbound(&released))
}

/// Delivers `joiner`'s notice from `released` and the fetched `welcome`, and
/// returns the output of joining.
pub fn join_from_notice<S: StateStore>(
    joiner: &mut TestClient<S>,
    joiner_identity: &SigningPublicKey,
    label: &str,
    released: &[wire_proto::OutboundItem],
    welcome: &[u8],
) -> ClientOutput {
    let notice = released
        .iter()
        .find(|item| {
            item.kind == wire_proto::OutboundKind::Pairwise as i32
                && item.destination == pigeon_core::mailbox_address(joiner_identity)
        })
        .expect("a notice for the joiner");
    let fetch = joiner
        .execute(
            ClientCommand::apply_pairwise_control(
                format!("{label}-notice"),
                notice.payload.clone(),
            )
            .unwrap(),
        )
        .unwrap();
    assert!(
        outbound(&fetch)
            .iter()
            .any(|item| item.kind == wire_proto::OutboundKind::GroupWelcomeFetch as i32),
        "the notice queues a fetch"
    );
    joiner
        .execute(
            ClientCommand::apply_group_welcome_drop(format!("{label}-fetched"), welcome.to_vec())
                .unwrap(),
        )
        .unwrap()
}

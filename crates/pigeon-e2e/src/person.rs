// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! People with several devices, and the host's directory that lists them.

use pigeon_core::{
    AccountName, ContactCard, DeviceList, ListedDevice, PersonId, PinnedDirectory, SigningKeypair,
};

use crate::{Peer, World};

pub const DIRECTORY: &str = "Example Accounts";

pub fn directory_key() -> SigningKeypair {
    SigningKeypair::from_seed(&[200; 32])
}

/// The key the directory moves to.
pub fn next_directory_key() -> SigningKeypair {
    SigningKeypair::from_seed(&[201; 32])
}

/// The host pins the directory, as it does each time it opens the client.
pub fn pin(peer: &Peer) {
    let key = directory_key().public_key();
    let directory = PinnedDirectory::new(DIRECTORY, vec![key]).expect("pin");
    peer.client().pin_directory(directory);
}

/// The host pins the directory's next key next to the one it has.
pub fn pin_next_key(peer: &Peer) {
    let keys = [directory_key(), next_directory_key()].map(|key| key.public_key());
    let directory = PinnedDirectory::new(DIRECTORY, keys.to_vec()).expect("pin");
    peer.client().pin_directory(directory);
    peer.kick();
}

pub fn account(name: &str) -> AccountName {
    AccountName::new(DIRECTORY, name).expect("account")
}

pub fn person(name: &str) -> PersonId {
    account(name).person_id()
}

/// A device of `name`'s that is online and signed in.
pub fn device(world: &World, label: &str, name: &str) -> Peer {
    device_on(world, label, name, &world.relay_url())
}

pub fn device_on(world: &World, label: &str, name: &str, relay_url: &str) -> Peer {
    let mut peer = world.peer_on(label, &[relay_url.to_owned()]);
    pin(&peer);
    peer.client().set_account(name).expect("set account");
    peer.go_online();
    peer
}

/// `devices` with the version of the list that first held each.
pub fn signed_list(name: &str, version: u64, devices: &[(&Peer, u64)]) -> Vec<u8> {
    signed_list_by(&directory_key(), name, version, devices)
}

pub fn signed_list_by(
    key: &SigningKeypair,
    name: &str,
    version: u64,
    devices: &[(&Peer, u64)],
) -> Vec<u8> {
    let devices = devices
        .iter()
        .map(|(device, added_version)| ListedDevice {
            card: ContactCard::decode(&device.client().card().expect("card")).expect("card"),
            added_version: *added_version,
        })
        .collect();
    DeviceList::new(account(name), version, 1_700_000_000_000, devices)
        .expect("list")
        .sign(key)
        .encode()
}

pub fn give(list: &[u8], peers: &[&Peer]) {
    for peer in peers {
        peer.client().apply_device_list(list).expect("list");
        peer.kick();
    }
}

pub fn add(peer: &Peer, name: &str) {
    peer.client().add_person(&person(name)).expect("add person");
    peer.kick();
}

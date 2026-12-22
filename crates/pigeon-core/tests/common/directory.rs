//! A host's directory: it signs device lists for accounts, honestly or not.

use pigeon_core::{
    AccountName, ContactCard, DeviceList, DirectoryError, HeldList, ListedDevice, PinnedDirectory,
    SigningKeypair, wire_proto,
};
use prost::Message;

use super::TestIdentity;

pub const DIRECTORY: &str = "Example Accounts";
pub const DIRECTORY_SEED: [u8; 32] = [200; 32];
pub const NEXT_DIRECTORY_SEED: [u8; 32] = [201; 32];

pub fn key() -> SigningKeypair {
    SigningKeypair::from_seed(&DIRECTORY_SEED)
}

pub fn pinned() -> PinnedDirectory {
    PinnedDirectory::new(DIRECTORY, vec![key().public_key()]).unwrap()
}

pub fn account(name: &str) -> AccountName {
    AccountName::new(DIRECTORY, name).unwrap()
}

/// The device whose root key comes from `seed`, listed since `added`.
pub fn device(seed: u8, added: u64) -> ListedDevice {
    ListedDevice {
        card: ContactCard::new(
            &TestIdentity::new(seed).root_public(),
            format!("Device {seed}"),
            vec!["wss://relay.example/ws".into()],
        )
        .unwrap(),
        added_version: added,
    }
}

pub fn list(name: &str, version: u64, devices: &[(u8, u64)]) -> DeviceList {
    let devices = devices
        .iter()
        .map(|(seed, added)| device(*seed, *added))
        .collect();
    DeviceList::new(account(name), version, 1_700_000_000_000, devices).unwrap()
}

/// A signed list as the server hands it out: version, then (seed, added).
pub fn signed(name: &str, version: u64, devices: &[(u8, u64)]) -> Vec<u8> {
    list(name, version, devices).sign(&key()).encode()
}

pub fn body_of(signed: &[u8]) -> wire_proto::DeviceList {
    let signed = wire_proto::SignedDeviceList::decode(signed).unwrap();
    wire_proto::DeviceList::decode(signed.body.as_slice()).unwrap()
}

/// Signs any body at all, as a directory that breaks the format would.
pub fn sign_body(body: &[u8], domain: &[u8], key: &SigningKeypair) -> Vec<u8> {
    wire_proto::SignedDeviceList {
        body: body.to_vec(),
        signature: key.sign(&[domain, body].concat()).to_vec(),
    }
    .encode_to_vec()
}

/// A list the directory signed after `change` broke it.
pub fn signed_after(change: impl FnOnce(&mut wire_proto::DeviceList)) -> Vec<u8> {
    let mut body = body_of(&signed("ada", 3, &[(1, 1), (2, 3)]));
    change(&mut body);
    sign_body(&body.encode_to_vec(), b"pigeon.device-list.v1", &key())
}

pub fn verify(signed: &[u8]) -> Result<HeldList, DirectoryError> {
    pinned().verify(signed)
}

/// One device more than an account may have.
pub fn nine_devices() -> Vec<u8> {
    signed_after(|list| {
        let mut devices: Vec<_> = (1..=9).map(|seed| device(seed, 1)).collect();
        devices.sort_by_key(|device| device.member_id());
        list.devices = devices
            .iter()
            .map(|device| wire_proto::ListedDevice {
                contact_card: device.card.encode(),
                added_version: 1,
            })
            .collect();
    })
}

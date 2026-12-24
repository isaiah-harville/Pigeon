// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! The signed list of an account's devices, and the pinned keys that check it.

use prost::Message;
use sha2::{Digest, Sha256};

use super::account::{AccountName, MAX_ACCOUNT_BYTES, MAX_DIRECTORY_BYTES};
use super::{DirectoryError, PersonId};
use crate::identity::{ContactCard, MemberId, Signature, SigningKeypair, SigningPublicKey};
use crate::wire::{MAX_CONTACT_CARD_BYTES, decode_bounded, proto};

const DEVICE_LIST_DOMAIN: &[u8] = b"pigeon.device-list.v1";
const MAX_LISTED_DEVICES: usize = 8;
/// The directory's keys while it moves from one to the next.
const MAX_PINNED_KEYS: usize = 2;
/// Room for eight of the largest cards and the longest names.
const MAX_BODY_BYTES: usize = 8 * 1024;
/// The body, the 3,309-byte signature, and their framing.
pub(crate) const MAX_DEVICE_LIST_BYTES: usize = MAX_BODY_BYTES + 3_309 + 16;

const _: () = assert!(
    MAX_LISTED_DEVICES * (MAX_CONTACT_CARD_BYTES + 32)
        + MAX_DIRECTORY_BYTES
        + MAX_ACCOUNT_BYTES
        + 64
        <= MAX_BODY_BYTES
);

/// A device the directory lists for an account.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListedDevice {
    pub card: ContactCard,
    /// The list version that first held the device, as the directory says.
    pub added_version: u64,
}

impl ListedDevice {
    pub fn member_id(&self) -> MemberId {
        self.card.member_id()
    }
}

/// What a directory states about one account: its devices, as a whole, at one
/// version. A list within the format is the only kind there is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceList {
    account: AccountName,
    version: u64,
    issued_at_ms: i64,
    devices: Vec<ListedDevice>,
}

impl DeviceList {
    /// Sorts `devices` as the format needs. No device may be listed twice.
    pub fn new(
        account: AccountName,
        version: u64,
        issued_at_ms: i64,
        mut devices: Vec<ListedDevice>,
    ) -> Result<Self, DirectoryError> {
        devices.sort_by_key(ListedDevice::member_id);
        Self {
            account,
            version,
            issued_at_ms,
            devices,
        }
        .checked()
    }

    pub fn account(&self) -> &AccountName {
        &self.account
    }

    pub fn version(&self) -> u64 {
        self.version
    }

    pub fn issued_at_ms(&self) -> i64 {
        self.issued_at_ms
    }

    /// The devices, in ascending order of member id.
    pub fn devices(&self) -> &[ListedDevice] {
        &self.devices
    }

    /// Signs this list as a directory does. A server in another language makes
    /// the same signature over the same bytes; `proto/directory/` has examples.
    pub fn sign(&self, key: &SigningKeypair) -> SignedDeviceList {
        let body = self.encode();
        SignedDeviceList {
            signature: key.sign(&transcript(&body)),
            body,
        }
    }

    fn encode(&self) -> Vec<u8> {
        proto::DeviceList {
            account: Some(self.account.to_proto()),
            version: self.version,
            issued_at_ms: self.issued_at_ms,
            devices: self
                .devices
                .iter()
                .map(|device| proto::ListedDevice {
                    contact_card: device.card.encode(),
                    added_version: device.added_version,
                })
                .collect(),
        }
        .encode_to_vec()
    }

    fn decode(body: &[u8]) -> Result<Self, DirectoryError> {
        let invalid = DirectoryError::InvalidList;
        let wire = proto::DeviceList::decode(body).map_err(|_| invalid("malformed body"))?;
        if wire.devices.len() > MAX_LISTED_DEVICES {
            return Err(TOO_MANY_DEVICES);
        }
        let account = wire.account.as_ref().ok_or(invalid("no account"))?;
        Self {
            account: AccountName::from_proto(account)?,
            version: wire.version,
            issued_at_ms: wire.issued_at_ms,
            devices: wire
                .devices
                .iter()
                .map(|device| {
                    Ok(ListedDevice {
                        card: ContactCard::decode(&device.contact_card)
                            .map_err(|_| invalid("a device's contact card is not valid"))?,
                        added_version: device.added_version,
                    })
                })
                .collect::<Result<_, DirectoryError>>()?,
        }
        .checked()
    }

    fn checked(self) -> Result<Self, DirectoryError> {
        let invalid = DirectoryError::InvalidList;
        if self.account.is_linked() {
            return Err(DirectoryError::ReservedName);
        }
        if self.version == 0 {
            return Err(invalid("versions start at 1"));
        }
        if self.issued_at_ms < 0 {
            return Err(invalid("the issue time is negative"));
        }
        if self.devices.len() > MAX_LISTED_DEVICES {
            return Err(TOO_MANY_DEVICES);
        }
        if !self
            .devices
            .is_sorted_by(|a, b| a.member_id() < b.member_id())
        {
            return Err(invalid(
                "devices must be in ascending order of member id, each once",
            ));
        }
        if !self
            .devices
            .iter()
            .all(|device| (1..=self.version).contains(&device.added_version))
        {
            return Err(invalid(
                "a device's added version must be 1 to the list's version",
            ));
        }
        Ok(self)
    }
}

const TOO_MANY_DEVICES: DirectoryError =
    DirectoryError::InvalidList("an account has at most 8 devices");

/// What a directory hands out for an account. [`PinnedDirectory::verify`] is
/// the only way to read it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignedDeviceList {
    body: Vec<u8>,
    signature: Signature,
}

impl SignedDeviceList {
    pub fn encode(&self) -> Vec<u8> {
        proto::SignedDeviceList {
            body: self.body.clone(),
            signature: self.signature.to_vec(),
        }
        .encode_to_vec()
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, DirectoryError> {
        let wire: proto::SignedDeviceList = decode_bounded(
            bytes,
            MAX_DEVICE_LIST_BYTES,
            DirectoryError::InvalidList("too large"),
            DirectoryError::InvalidList("malformed encoding"),
        )?;
        if wire.body.len() > MAX_BODY_BYTES {
            return Err(DirectoryError::InvalidList("too large"));
        }
        Ok(Self {
            signature: Signature::from_bytes(&wire.signature)
                .map_err(|_| DirectoryError::Untrusted)?,
            body: wire.body,
        })
    }
}

fn transcript(body: &[u8]) -> Vec<u8> {
    [DEVICE_LIST_DOMAIN, body].concat()
}

/// A list whose signature a pinned key made, or the devices that vouched for
/// each other. Only this type reaches a [`super::Person`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HeldList {
    list: DeviceList,
    digest: [u8; 32],
    signed: Vec<u8>,
}

impl HeldList {
    pub fn list(&self) -> &DeviceList {
        &self.list
    }

    /// SHA-256 of the signed body. With the version it names the list, so two
    /// clients can tell whether a directory showed them different ones.
    pub fn digest(&self) -> [u8; 32] {
        self.digest
    }

    /// Whether both name the same devices, with the same cards.
    pub(crate) fn has_same_devices(&self, other: &Self) -> bool {
        self.list.devices == other.list.devices
    }

    /// The encoded [`SignedDeviceList`], as received. Empty for linked devices,
    /// which no directory signs.
    pub fn signed(&self) -> &[u8] {
        &self.signed
    }

    pub(crate) fn lists(&self, device: &MemberId) -> bool {
        self.card_of(device).is_some()
    }

    pub fn card_of(&self, device: &MemberId) -> Option<&ContactCard> {
        self.list
            .devices
            .iter()
            .find(|listed| listed.member_id() == *device)
            .map(|listed| &listed.card)
    }

    pub fn person_id(&self) -> PersonId {
        self.list.account.person_id()
    }

    /// Reads back a list that was verified before it was stored. The key that
    /// signed it may not be pinned any more.
    pub(crate) fn from_stored(signed: &[u8]) -> Result<Self, DirectoryError> {
        Self::read(SignedDeviceList::decode(signed)?, signed)
    }

    /// Devices that vouched for each other. The list has no signature, so it
    /// passes for no directory's.
    pub(super) fn linked(
        account: AccountName,
        version: u64,
        digest: [u8; 32],
        cards: impl IntoIterator<Item = ContactCard>,
    ) -> Self {
        let mut devices: Vec<_> = cards
            .into_iter()
            .map(|card| ListedDevice {
                card,
                added_version: 1,
            })
            .collect();
        devices.sort_by_key(ListedDevice::member_id);
        Self {
            list: DeviceList {
                account,
                version,
                issued_at_ms: 0,
                devices,
            },
            digest,
            signed: Vec::new(),
        }
    }

    fn read(parsed: SignedDeviceList, signed: &[u8]) -> Result<Self, DirectoryError> {
        Ok(Self {
            list: DeviceList::decode(&parsed.body)?,
            digest: Sha256::digest(&parsed.body).into(),
            signed: signed.to_vec(),
        })
    }

    /// `None` for linked devices, whose version is this client's own count.
    pub(crate) fn stamp(&self) -> Option<proto::ListStamp> {
        (!self.list.account.is_linked()).then(|| proto::ListStamp {
            version: self.list.version,
            digest: self.digest.to_vec(),
        })
    }
}

/// The directory a host trusts to list devices: its name and its signing
/// keys, which ship inside the host's app. Two keys, the old one first, let a
/// directory change keys without an app update on the same day. After a theft
/// the host pins only the new key: a list the stolen key signed then stops
/// binding, however high its version, and no other is taken.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PinnedDirectory {
    name: String,
    keys: Vec<SigningPublicKey>,
}

impl PinnedDirectory {
    pub fn new(name: &str, keys: Vec<SigningPublicKey>) -> Result<Self, DirectoryError> {
        let name = AccountName::new(name, "any")?.directory().to_owned();
        if keys.is_empty() || keys.len() > MAX_PINNED_KEYS || keys.first() == keys.get(1) {
            return Err(DirectoryError::KeyCount);
        }
        Ok(Self { name, keys })
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// Names a directory's signing key, as `GroupCommitHeld` does: SHA-256 of
    /// `pigeon.device-list.signer.v1` and the key.
    pub fn key_id(key: &SigningPublicKey) -> [u8; 32] {
        signer_id(key)
    }

    /// Checks an encoded [`SignedDeviceList`]: the signature first, over the
    /// bytes as received, and only then what they say.
    pub fn verify(&self, signed: &[u8]) -> Result<HeldList, DirectoryError> {
        let parsed = SignedDeviceList::decode(signed)?;
        self.signer(&parsed).ok_or(DirectoryError::Untrusted)?;
        let held = HeldList::read(parsed, signed)?;
        if held.list.account.directory() != self.name {
            return Err(DirectoryError::OtherDirectory);
        }
        Ok(held)
    }

    /// Which pinned key signed `held`, or `None` once that key is not pinned
    /// any more.
    pub(crate) fn signer_of(&self, held: &HeldList) -> Option<usize> {
        self.signer(&SignedDeviceList::decode(&held.signed).ok()?)
    }

    fn signer(&self, list: &SignedDeviceList) -> Option<usize> {
        let transcript = transcript(&list.body);
        self.keys
            .iter()
            .position(|key| key.verify(&transcript, &list.signature).is_ok())
    }
}

/// Names a directory's signing key: SHA-256 of the domain and the key.
pub(crate) type SignerId = [u8; 32];

fn signer_id(key: &SigningPublicKey) -> SignerId {
    let mut hash = Sha256::new();
    hash.update(b"pigeon.device-list.signer.v1");
    hash.update(key.as_bytes());
    hash.finalize().into()
}

/// A device list as the evidence for a group change. Everyone in the group
/// draws the same conclusion from it; only whether to trust it is their own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupList {
    held: HeldList,
    signer: SignerId,
    is_trusted: bool,
    /// The pinned keys that a list from `signer` cannot replace: its own and
    /// those that come after it.
    not_replaced: Vec<SignerId>,
}

impl GroupList {
    /// Reads a list that says it comes from `signer`. One this client cannot
    /// check, because its host pinned no such key, is read but not trusted. One
    /// that names the wrong key is refused.
    pub(crate) fn read(
        directory: Option<&PinnedDirectory>,
        signed: &[u8],
        signer: SignerId,
    ) -> Result<Self, DirectoryError> {
        let keys = directory.map_or(&[][..], |directory| &directory.keys);
        let rank = keys.iter().position(|key| signer_id(key) == signer);
        let held = HeldList::from_stored(signed)?;
        if directory.and_then(|directory| directory.signer_of(&held)) != rank {
            return Err(DirectoryError::Untrusted);
        }
        Ok(Self {
            held,
            signer,
            is_trusted: rank.is_some(),
            not_replaced: keys
                .iter()
                .skip(rank.unwrap_or(keys.len()))
                .map(signer_id)
                .collect(),
        })
    }

    /// `held` as evidence, or `None` once the key that signed it is not pinned
    /// any more.
    pub(crate) fn vouched(directory: &PinnedDirectory, held: &HeldList) -> Option<Self> {
        let signer = signer_id(directory.keys.get(directory.signer_of(held)?)?);
        Self::read(Some(directory), held.signed(), signer).ok()
    }

    pub(crate) fn held(&self) -> &HeldList {
        &self.held
    }

    pub(crate) fn signer(&self) -> SignerId {
        self.signer
    }

    pub(crate) fn is_trusted(&self) -> bool {
        self.is_trusted
    }

    /// Whether this list may restart the versions of one from `signer`: that
    /// key is not pinned any more, or comes before this list's.
    pub(crate) fn replaces(&self, signer: &SignerId) -> bool {
        *signer != self.signer && !self.not_replaced.contains(signer)
    }
}

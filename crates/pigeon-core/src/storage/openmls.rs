use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, HashSet};

use openmls::prelude::{KeyPackage, KeyPackageBundle};
use openmls_rust_crypto::{MemoryStorage, RustCrypto};
use openmls_traits::OpenMlsProvider;
use openmls_traits::storage::StorageProvider;
use zeroize::Zeroize;

use super::mls_state::{by_owner, owner_of};
use super::openmls_codec::{decode_json, encode_json};
use crate::Error;
use crate::wire::MAX_MLS_OBJECT_BYTES;

/// First byte of an exported OpenMLS checkpoint. Version 2 stores each value
/// with the compact codec in `openmls_codec`; version 1 stored OpenMLS's JSON.
const CHECKPOINT_FORMAT: u8 = 2;
/// How `MemoryStorage` starts the storage key of a KeyPackage.
pub(super) const KEY_PACKAGE_LABEL: &[u8] = b"KeyPackage";
const MAX_STORAGE_ENTRIES: usize = 65_536;
const MAX_STORAGE_BYTES: usize = 64 * MAX_MLS_OBJECT_BYTES;

#[derive(Debug, Default)]
pub(crate) struct TransactionalOpenMlsProvider {
    crypto: RustCrypto,
    storage: MemoryStorage,
}

impl OpenMlsProvider for TransactionalOpenMlsProvider {
    type CryptoProvider = RustCrypto;
    type RandProvider = RustCrypto;
    type StorageProvider = MemoryStorage;

    fn storage(&self) -> &Self::StorageProvider {
        &self.storage
    }

    fn crypto(&self) -> &Self::CryptoProvider {
        &self.crypto
    }

    fn rand(&self) -> &Self::RandProvider {
        &self.crypto
    }
}

/// Copy-on-write OpenMLS state used for one Pigeon transaction. Construct from
/// the durable checkpoint, mutate only this candidate, and export it only when
/// the surrounding Pigeon checkpoint is ready to replace atomically.
///
/// Checkpoint format: [`CHECKPOINT_FORMAT`], an entry count, then each entry as
/// a length-prefixed storage key and a length-prefixed compact value, sorted by
/// key. Counts and lengths are big-endian `u32`.
///
/// A transaction usually changes few entries, so the storage keeps each entry
/// as it was imported and exports an unchanged entry's compact bytes as they
/// were instead of encoding its JSON again.
#[derive(Debug, Default)]
pub struct TransactionalOpenMlsStorage {
    provider: TransactionalOpenMlsProvider,
    imported: HashMap<Vec<u8>, ImportedEntry>,
    /// Whether the client has KeyPackages that were not imported.
    pub(super) lacks_key_packages: bool,
}

#[derive(Debug)]
struct ImportedEntry {
    json: Vec<u8>,
    compact: Vec<u8>,
}

impl TransactionalOpenMlsStorage {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn from_checkpoint(bytes: &[u8]) -> Result<Self, Error> {
        let mut storage = Self::new();
        storage.import(bytes)?;
        Ok(storage)
    }

    pub fn export_checkpoint(&self) -> Result<Vec<u8>, Error> {
        self.encode(self.provider.storage.values.read().unwrap().iter())
    }

    /// Adds the entries of a checkpoint that holds none of those already here.
    pub(super) fn import(&mut self, checkpoint: &[u8]) -> Result<(), Error> {
        let mut cursor = Cursor::new(checkpoint);
        let count = read_entry_count(&mut cursor)?;
        let values = self.provider.storage.values.get_mut().unwrap();
        for _ in 0..count {
            let key = cursor.read_bytes()?.to_vec();
            let compact = cursor.read_bytes()?.to_vec();
            let json = decode_json(&compact)?;
            values.insert(key.clone(), json.clone());
            self.imported.insert(key, ImportedEntry { json, compact });
        }
        if !cursor.is_finished() {
            return Err(Error::Serialization);
        }
        Ok(())
    }

    pub(super) fn imported_owners(&self) -> HashSet<Vec<u8>> {
        self.imported.keys().map(|key| owner_of(key)).collect()
    }

    pub(super) fn encode_by_owner(&self) -> Result<BTreeMap<Vec<u8>, Vec<u8>>, Error> {
        let values = self.provider.storage.values.read().unwrap();
        by_owner(values.iter().map(|(key, value)| (key.as_slice(), value)))
            .into_iter()
            .map(|(owner, entries)| Ok((owner, self.encode(entries)?)))
            .collect()
    }

    fn encode<'a>(
        &self,
        entries: impl IntoIterator<Item = (impl AsRef<[u8]> + 'a, &'a Vec<u8>)>,
    ) -> Result<Vec<u8>, Error> {
        let encoded = entries
            .into_iter()
            .map(|(key, value)| {
                let key = key.as_ref().to_vec();
                match self.imported.get(&key).filter(|entry| entry.json == *value) {
                    Some(entry) => Ok((key, Cow::Borrowed(entry.compact.as_slice()))),
                    None => {
                        let mut compact = Vec::new();
                        encode_json(value, &mut compact)?;
                        Ok((key, Cow::Owned(compact)))
                    }
                }
            })
            .collect::<Result<Vec<_>, Error>>()?;
        write_entries(encoded)
    }

    /// Every KeyPackage whose private keys are stored.
    pub(crate) fn key_packages(&self) -> Result<Vec<KeyPackage>, Error> {
        self.require_key_packages()?;
        self.provider
            .storage
            .values
            .read()
            .unwrap()
            .iter()
            .filter(|(key, _)| key.starts_with(KEY_PACKAGE_LABEL))
            .map(|(_, json)| {
                serde_json::from_slice::<KeyPackageBundle>(json)
                    .map(|bundle| bundle.key_package().clone())
                    .map_err(|_| Error::Serialization)
            })
            .collect()
    }

    /// Forgets a KeyPackage's private keys.
    pub(crate) fn delete_key_package(&self, key_package: &KeyPackage) -> Result<(), Error> {
        let reference = key_package
            .hash_ref(self.provider.crypto())
            .map_err(|_| Error::Serialization)?;
        StorageProvider::delete_key_package(&self.provider.storage, &reference)
            .map_err(|_| Error::Serialization)
    }

    /// Fails unless this storage was opened with the KeyPackages, so that one
    /// it does not hold is never taken for one that does not exist.
    pub(crate) fn require_key_packages(&self) -> Result<(), Error> {
        if self.lacks_key_packages {
            return Err(Error::Serialization);
        }
        Ok(())
    }

    pub fn entry_count(&self) -> usize {
        self.provider.storage.values.read().unwrap().len()
    }

    pub(crate) fn provider(&self) -> &TransactionalOpenMlsProvider {
        &self.provider
    }
}

impl Drop for TransactionalOpenMlsStorage {
    fn drop(&mut self) {
        let mut values = self.provider.storage.values.write().unwrap();
        for (mut key, mut value) in values.drain() {
            key.zeroize();
            value.zeroize();
        }
        for (mut key, mut entry) in self.imported.drain() {
            key.zeroize();
            entry.json.zeroize();
            entry.compact.zeroize();
        }
    }
}

/// Reads the format byte and the entry count that start a checkpoint.
pub(super) fn read_entry_count(cursor: &mut Cursor) -> Result<usize, Error> {
    if cursor.bytes.len() > MAX_STORAGE_BYTES {
        return Err(Error::ResourceLimit("OpenMLS checkpoint bytes"));
    }
    let format = *cursor.bytes.first().ok_or(Error::Serialization)?;
    if format != CHECKPOINT_FORMAT {
        return Err(Error::UnsupportedVersion {
            kind: "OpenMLS checkpoint",
            version: u32::from(format),
        });
    }
    cursor.position = 1;
    let count = cursor.read_u32()? as usize;
    if count > MAX_STORAGE_ENTRIES {
        return Err(Error::ResourceLimit("OpenMLS storage entries"));
    }
    Ok(count)
}

pub(super) fn write_entries<K: AsRef<[u8]>, V: AsRef<[u8]>>(
    mut entries: Vec<(K, V)>,
) -> Result<Vec<u8>, Error> {
    if entries.len() > MAX_STORAGE_ENTRIES {
        return Err(Error::ResourceLimit("OpenMLS storage entries"));
    }
    entries.sort_unstable_by(|left, right| left.0.as_ref().cmp(right.0.as_ref()));
    let mut output = vec![CHECKPOINT_FORMAT];
    write_u32(&mut output, entries.len())?;
    for (key, compact) in entries {
        write_bytes(&mut output, key.as_ref())?;
        write_bytes(&mut output, compact.as_ref())?;
        if output.len() > MAX_STORAGE_BYTES {
            return Err(Error::ResourceLimit("OpenMLS checkpoint bytes"));
        }
    }
    Ok(output)
}

fn write_u32(output: &mut Vec<u8>, value: usize) -> Result<(), Error> {
    let value = u32::try_from(value).map_err(|_| Error::Serialization)?;
    output.extend_from_slice(&value.to_be_bytes());
    Ok(())
}

fn write_bytes(output: &mut Vec<u8>, bytes: &[u8]) -> Result<(), Error> {
    write_u32(output, bytes.len())?;
    output.extend_from_slice(bytes);
    Ok(())
}

pub(super) struct Cursor<'a> {
    bytes: &'a [u8],
    position: usize,
}

impl<'a> Cursor<'a> {
    pub(super) fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, position: 0 }
    }

    fn read_u32(&mut self) -> Result<u32, Error> {
        let end = self.position.checked_add(4).ok_or(Error::Serialization)?;
        let bytes: [u8; 4] = self
            .bytes
            .get(self.position..end)
            .ok_or(Error::Serialization)?
            .try_into()
            .map_err(|_| Error::Serialization)?;
        self.position = end;
        Ok(u32::from_be_bytes(bytes))
    }

    pub(super) fn read_bytes(&mut self) -> Result<&'a [u8], Error> {
        let length = self.read_u32()? as usize;
        let end = self
            .position
            .checked_add(length)
            .ok_or(Error::Serialization)?;
        let bytes = self
            .bytes
            .get(self.position..end)
            .ok_or(Error::Serialization)?;
        self.position = end;
        Ok(bytes)
    }

    pub(super) fn is_finished(&self) -> bool {
        self.position == self.bytes.len()
    }
}

#[cfg(test)]
mod tests {
    use super::TransactionalOpenMlsStorage;

    fn storage_with(entries: &[(&[u8], &[u8])]) -> TransactionalOpenMlsStorage {
        let storage = TransactionalOpenMlsStorage::new();
        let mut values = storage.provider.storage.values.write().unwrap();
        for (key, json) in entries {
            values.insert(key.to_vec(), json.to_vec());
        }
        drop(values);
        storage
    }

    fn json_of(storage: &TransactionalOpenMlsStorage, key: &[u8]) -> Vec<u8> {
        storage.provider.storage.values.read().unwrap()[key].clone()
    }

    fn checkpoint_of(entries: &[(&[u8], &[u8])]) -> Vec<u8> {
        storage_with(entries).export_checkpoint().unwrap()
    }

    #[test]
    fn an_unchanged_import_exports_the_same_checkpoint() {
        let checkpoint = checkpoint_of(&[(b"a", br#"{"epoch":1}"#), (b"b", b"[1,2,3]")]);

        let restored = TransactionalOpenMlsStorage::from_checkpoint(&checkpoint).unwrap();

        assert_eq!(restored.export_checkpoint().unwrap(), checkpoint);
    }

    #[test]
    fn a_changed_entry_is_encoded_again_on_export() {
        let checkpoint = checkpoint_of(&[(b"a", br#"{"epoch":1}"#), (b"b", b"[1,2,3]")]);
        let restored = TransactionalOpenMlsStorage::from_checkpoint(&checkpoint).unwrap();
        restored
            .provider
            .storage
            .values
            .write()
            .unwrap()
            .insert(b"a".to_vec(), br#"{"epoch":2}"#.to_vec());

        let exported = restored.export_checkpoint().unwrap();

        let reloaded = TransactionalOpenMlsStorage::from_checkpoint(&exported).unwrap();
        assert_eq!(json_of(&reloaded, b"a"), br#"{"epoch":2}"#);
        assert_eq!(json_of(&reloaded, b"b"), b"[1,2,3]");
        assert_eq!(
            exported,
            checkpoint_of(&[(b"a", br#"{"epoch":2}"#), (b"b", b"[1,2,3]")])
        );
    }

    #[test]
    fn a_removed_entry_is_not_exported() {
        let checkpoint = checkpoint_of(&[(b"a", b"1"), (b"b", b"2")]);
        let restored = TransactionalOpenMlsStorage::from_checkpoint(&checkpoint).unwrap();
        restored
            .provider
            .storage
            .values
            .write()
            .unwrap()
            .remove(b"a".as_slice());

        let exported = restored.export_checkpoint().unwrap();

        assert_eq!(exported, checkpoint_of(&[(b"b", b"2")]));
    }
}

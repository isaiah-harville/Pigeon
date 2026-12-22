// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Passphrase-sealed local storage for the terminal client.
//!
//! A terminal machine has no Keychain or Secure Enclave, so every secret the
//! client keeps (the ML-DSA-65 identity seeds, the core checkpoint that holds the
//! MLS chat state, and the message history) is sealed with XChaCha20-Poly1305
//! under a 32-byte key stretched from the user's passphrase with Argon2id. Only
//! the KDF parameters and salt are stored in the clear.
//!
//! Each sealed file binds its purpose label as associated data, so one file
//! can never be substituted for another. Writes go to a temporary file that is
//! fsynced and then renamed over the target, so a crash leaves either the old
//! or the new generation readable, never a torn one.

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use argon2::{Algorithm, Argon2, Params, Version};
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::directory;
use crate::identity::{IDENTITY_LABEL, MLS_IDENTITY_LABEL};

const HEADER_FILE: &str = "vault.json";
const LOCK_FILE: &str = "vault.lock";
const SEALED_SUFFIX: &str = ".sealed";
/// Everything creating an identity seals.
const FIRST_LABELS: [&str; 3] = [IDENTITY_LABEL, MLS_IDENTITY_LABEL, directory::LABEL];
/// Format 2 holds ML-DSA-65 identity seeds and MLS chat state. Format 1 held
/// Ed25519 and Olm state and is refused, never migrated.
const VAULT_VERSION: u32 = 2;
const CLASSICAL_VAULT_VERSION: u32 = 1;
const SEALED_MAGIC: &[u8; 4] = b"PGV2";
const NONCE_LEN: usize = 24;
const SALT_LEN: usize = 16;
const KEY_LEN: usize = 32;
/// Domain separation for every sealed file's associated data.
const AAD_PREFIX: &str = "pigeon-cli.vault.v2:";

#[derive(Debug)]
pub enum VaultError {
    Io(std::io::Error),
    /// The passphrase did not open the vault, or a sealed file was tampered with.
    Unseal,
    Corrupt(&'static str),
    AlreadyExists,
    NotInitialized,
    /// A format 1 vault, from before post-quantum identities. Its Ed25519
    /// seed is never reused as an ML-DSA seed.
    ClassicalIdentity,
    /// Another Pigeon process holds the vault. Two writers would fork the
    /// ratchet state, so this is a hard stop rather than a wait.
    Busy,
    Kdf,
}

impl std::fmt::Display for VaultError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(error) => write!(f, "storage error: {error}"),
            Self::Unseal => f.write_str("wrong passphrase or tampered vault"),
            Self::Corrupt(what) => write!(f, "vault file is corrupt: {what}"),
            Self::AlreadyExists => f.write_str("a Pigeon identity already exists here"),
            Self::NotInitialized => f.write_str("no Pigeon identity here; run `pigeon init` first"),
            Self::ClassicalIdentity => f.write_str(
                "this vault holds a classical (pre-post-quantum) identity that Pigeon no longer opens; run `pigeon --home <new directory> init`, share your new card, and re-add your contacts",
            ),
            Self::Busy => f.write_str("another Pigeon process is using this vault"),
            Self::Kdf => f.write_str("passphrase key derivation failed"),
        }
    }
}

impl std::error::Error for VaultError {}

impl From<std::io::Error> for VaultError {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}

#[derive(Serialize, Deserialize)]
struct Header {
    version: u32,
    kdf: String,
    m_cost_kib: u32,
    t_cost: u32,
    p_cost: u32,
    salt: String,
}

/// KDF cost. Interactive-grade Argon2id (64 MiB, 3 passes) by default; tests
/// use a cheap profile so the suite stays fast.
#[derive(Clone, Copy, Debug)]
pub struct KdfCost {
    pub m_cost_kib: u32,
    pub t_cost: u32,
    pub p_cost: u32,
}

impl Default for KdfCost {
    fn default() -> Self {
        Self {
            m_cost_kib: 64 * 1024,
            t_cost: 3,
            p_cost: 1,
        }
    }
}

pub struct Vault {
    dir: PathBuf,
    key: Zeroizing<[u8; KEY_LEN]>,
    /// Held for the life of the vault; the OS releases the lock if we crash.
    _lock: File,
}

impl Vault {
    /// Whether `dir` holds a vault to open. What a `create` that a crash cut
    /// short left behind is not one, and [`Vault::create`] replaces it.
    pub fn exists(dir: &Path) -> bool {
        dir.join(HEADER_FILE).is_file() && !is_unfinished(dir).unwrap_or(false)
    }

    pub(crate) fn is_unfinished(&self) -> Result<bool, VaultError> {
        Ok(is_unfinished(&self.dir)?)
    }

    /// Creates a fresh vault. Fails if one already exists so an identity is
    /// never silently replaced.
    pub fn create(dir: &Path, passphrase: &str, cost: KdfCost) -> Result<Self, VaultError> {
        create_private_dir(dir)?;
        if !is_unfinished(dir)? {
            return Err(VaultError::AlreadyExists);
        }
        let lock = acquire_lock(dir)?;
        if !is_unfinished(dir)? {
            return Err(VaultError::AlreadyExists);
        }
        for label in FIRST_LABELS {
            match fs::remove_file(sealed_path(dir, label)) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                    return Err(error.into())
                }
                _ => {}
            }
        }
        let mut salt = [0u8; SALT_LEN];
        getrandom::getrandom(&mut salt).map_err(|_| VaultError::Kdf)?;
        let header = Header {
            version: VAULT_VERSION,
            kdf: "argon2id".into(),
            m_cost_kib: cost.m_cost_kib,
            t_cost: cost.t_cost,
            p_cost: cost.p_cost,
            salt: hex::encode(salt),
        };
        let key = derive_key(passphrase, &header)?;
        let bytes =
            serde_json::to_vec_pretty(&header).map_err(|_| VaultError::Corrupt("header"))?;
        write_atomic(&dir.join(HEADER_FILE), &bytes)?;
        Ok(Self {
            dir: dir.to_path_buf(),
            key,
            _lock: lock,
        })
    }

    /// Opens an existing vault. The passphrase is checked by the caller's first
    /// `open` of a sealed file (AEAD failure means a wrong passphrase).
    pub fn open(dir: &Path, passphrase: &str) -> Result<Self, VaultError> {
        if !dir.join(HEADER_FILE).is_file() {
            return Err(VaultError::NotInitialized);
        }
        let lock = acquire_lock(dir)?;
        let bytes = fs::read(dir.join(HEADER_FILE))?;
        let header: Header =
            serde_json::from_slice(&bytes).map_err(|_| VaultError::Corrupt("header"))?;
        if header.version == CLASSICAL_VAULT_VERSION {
            return Err(VaultError::ClassicalIdentity);
        }
        if header.version != VAULT_VERSION || header.kdf != "argon2id" {
            return Err(VaultError::Corrupt("unsupported vault version"));
        }
        let key = derive_key(passphrase, &header)?;
        Ok(Self {
            dir: dir.to_path_buf(),
            key,
            _lock: lock,
        })
    }

    #[cfg(test)]
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Seals `plaintext` under `label` and durably replaces `<label>.sealed`.
    pub fn store(&self, label: &str, plaintext: &[u8]) -> Result<(), VaultError> {
        #[cfg(test)]
        STORES.with(|count| count.set(count.get() + 1));
        let sealed = self.seal(label, plaintext)?;
        write_atomic(&self.path(label), &sealed)
    }

    /// Reads and authenticates `<label>.sealed`; `None` if it does not exist.
    pub fn load(&self, label: &str) -> Result<Option<Zeroizing<Vec<u8>>>, VaultError> {
        #[cfg(test)]
        LOADS.with(|count| count.set(count.get() + 1));
        let bytes = match fs::read(self.path(label)) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        self.unseal(label, &bytes).map(Some)
    }

    fn path(&self, label: &str) -> PathBuf {
        sealed_path(&self.dir, label)
    }

    fn seal(&self, label: &str, plaintext: &[u8]) -> Result<Vec<u8>, VaultError> {
        let cipher = XChaCha20Poly1305::new(self.key.as_ref().into());
        let mut nonce = [0u8; NONCE_LEN];
        getrandom::getrandom(&mut nonce).map_err(|_| VaultError::Kdf)?;
        let aad = format!("{AAD_PREFIX}{label}");
        let ciphertext = cipher
            .encrypt(
                XNonce::from_slice(&nonce),
                Payload {
                    msg: plaintext,
                    aad: aad.as_bytes(),
                },
            )
            .map_err(|_| VaultError::Unseal)?;
        let mut out = Vec::with_capacity(4 + NONCE_LEN + ciphertext.len());
        out.extend_from_slice(SEALED_MAGIC);
        out.extend_from_slice(&nonce);
        out.extend_from_slice(&ciphertext);
        Ok(out)
    }

    fn unseal(&self, label: &str, sealed: &[u8]) -> Result<Zeroizing<Vec<u8>>, VaultError> {
        if sealed.len() < 4 + NONCE_LEN || &sealed[..4] != SEALED_MAGIC {
            return Err(VaultError::Corrupt("sealed file header"));
        }
        let cipher = XChaCha20Poly1305::new(self.key.as_ref().into());
        let aad = format!("{AAD_PREFIX}{label}");
        cipher
            .decrypt(
                XNonce::from_slice(&sealed[4..4 + NONCE_LEN]),
                Payload {
                    msg: &sealed[4 + NONCE_LEN..],
                    aad: aad.as_bytes(),
                },
            )
            .map(Zeroizing::new)
            .map_err(|_| VaultError::Unseal)
    }
}

fn derive_key(passphrase: &str, header: &Header) -> Result<Zeroizing<[u8; KEY_LEN]>, VaultError> {
    let salt = hex::decode(&header.salt).map_err(|_| VaultError::Corrupt("salt"))?;
    if salt.len() != SALT_LEN {
        return Err(VaultError::Corrupt("salt"));
    }
    let params = Params::new(
        header.m_cost_kib,
        header.t_cost,
        header.p_cost,
        Some(KEY_LEN),
    )
    .map_err(|_| VaultError::Corrupt("kdf parameters"))?;
    let argon = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
    let mut key = Zeroizing::new([0u8; KEY_LEN]);
    argon
        .hash_password_into(passphrase.as_bytes(), &salt, key.as_mut())
        .map_err(|_| VaultError::Kdf)?;
    Ok(key)
}

fn sealed_path(dir: &Path, label: &str) -> PathBuf {
    dir.join(format!("{label}{SEALED_SUFFIX}"))
}

/// Whether nothing in `dir` was ever used: it holds only what creating an
/// identity writes, and not all of it. No caller was handed that identity,
/// so replacing it loses nothing. Any other sealed file, such as a core
/// checkpoint or a host's own state, means the vault is in use.
fn is_unfinished(dir: &Path) -> std::io::Result<bool> {
    let mut sealed = Vec::new();
    for entry in fs::read_dir(dir)? {
        let name = entry?.file_name().to_string_lossy().into_owned();
        if let Some(label) = name.strip_suffix(SEALED_SUFFIX) {
            sealed.push(label.to_owned());
        }
    }
    let has = |wanted: &str| sealed.iter().any(|label| label == wanted);
    let only_first = sealed
        .iter()
        .all(|label| FIRST_LABELS.contains(&label.as_str()));
    Ok(only_first && !(has(IDENTITY_LABEL) && has(directory::LABEL)))
}

fn acquire_lock(dir: &Path) -> Result<File, VaultError> {
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join(LOCK_FILE))?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(fs::TryLockError::WouldBlock) => Err(VaultError::Busy),
        Err(fs::TryLockError::Error(error)) => Err(error.into()),
    }
}

fn create_private_dir(dir: &Path) -> Result<(), VaultError> {
    fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

/// Writes `bytes` to a sibling temp file, fsyncs it, renames it over `path`,
/// then fsyncs the directory so the rename itself is durable.
fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), VaultError> {
    Ok(write_durably(&path.with_extension("tmp"), path, bytes)?)
}

/// Writes `bytes` to `tmp` (owner-only), fsyncs it, renames it to `target`,
/// and fsyncs the directory. Returns only once all of it is on stable
/// storage, so a crash leaves `target` whole or absent.
pub(crate) fn write_durably(tmp: &Path, target: &Path, bytes: &[u8]) -> std::io::Result<()> {
    {
        let mut options = OpenOptions::new();
        options.create(true).truncate(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(tmp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
    }
    fs::rename(tmp, target)?;
    #[cfg(unix)]
    if let Some(parent) = target.parent() {
        File::open(parent)?.sync_all()?;
    }
    Ok(())
}

#[cfg(test)]
thread_local! {
    /// Sealed writes made on this thread, for tests that bound them.
    pub(crate) static STORES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Sealed reads made on this thread, for tests that bound them.
    pub(crate) static LOADS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(crate) const TEST_COST: KdfCost = KdfCost {
    m_cost_kib: 256,
    t_cost: 1,
    p_cost: 1,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_and_rejects_wrong_passphrase() {
        let dir = tempfile::tempdir().unwrap();
        {
            let vault = Vault::create(dir.path(), "correct horse", TEST_COST).unwrap();
            vault.store("identity", b"seed bytes").unwrap();
            assert_eq!(&**vault.load("identity").unwrap().unwrap(), b"seed bytes");
            assert!(vault.load("missing").unwrap().is_none());
        }
        let wrong = Vault::open(dir.path(), "battery staple").unwrap();
        assert!(matches!(wrong.load("identity"), Err(VaultError::Unseal)));
    }

    #[test]
    fn a_format_1_vault_is_refused_with_a_reinit_message() {
        let dir = tempfile::tempdir().unwrap();
        drop(Vault::create(dir.path(), "pw", TEST_COST).unwrap());
        let header_path = dir.path().join(HEADER_FILE);
        let header = fs::read_to_string(&header_path).unwrap();
        assert!(header.contains("\"version\": 2"));
        fs::write(
            &header_path,
            header.replace("\"version\": 2", "\"version\": 1"),
        )
        .unwrap();
        let error = Vault::open(dir.path(), "pw").err().unwrap();
        assert!(matches!(error, VaultError::ClassicalIdentity));
        assert!(error
            .to_string()
            .contains("pigeon --home <new directory> init"));
    }

    #[test]
    fn a_format_1_sealed_file_does_not_open() {
        let dir = tempfile::tempdir().unwrap();
        let vault = Vault::create(dir.path(), "pw", TEST_COST).unwrap();
        vault.store("identity.mldsa65", b"seed").unwrap();
        let path = dir.path().join("identity.mldsa65.sealed");
        let mut sealed = fs::read(&path).unwrap();
        sealed[..4].copy_from_slice(b"PGV1");
        fs::write(&path, sealed).unwrap();
        assert!(matches!(
            vault.load("identity.mldsa65"),
            Err(VaultError::Corrupt(_))
        ));
    }

    #[test]
    fn a_sealed_file_cannot_stand_in_for_another_label() {
        let dir = tempfile::tempdir().unwrap();
        let vault = Vault::create(dir.path(), "pw", TEST_COST).unwrap();
        vault.store("history", b"secret").unwrap();
        fs::copy(
            dir.path().join("history.sealed"),
            dir.path().join("identity.sealed"),
        )
        .unwrap();
        assert!(matches!(vault.load("identity"), Err(VaultError::Unseal)));
    }

    #[test]
    fn refuses_to_overwrite_or_share_a_vault() {
        let dir = tempfile::tempdir().unwrap();
        let vault = Vault::create(dir.path(), "pw", TEST_COST).unwrap();
        vault.store("history", b"a host's own state").unwrap();
        assert!(matches!(
            Vault::create(dir.path(), "pw", TEST_COST),
            Err(VaultError::AlreadyExists)
        ));
        assert!(matches!(
            Vault::open(dir.path(), "pw"),
            Err(VaultError::Busy)
        ));
        drop(vault);
        assert!(Vault::open(dir.path(), "pw").is_ok());
    }

    #[cfg(unix)]
    #[test]
    fn sealed_files_are_owner_only() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let vault = Vault::create(dir.path().join("home").as_path(), "pw", TEST_COST).unwrap();
        vault.store("identity", b"x").unwrap();
        let mode = fs::metadata(vault.dir().join("identity.sealed"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
        let dir_mode = fs::metadata(vault.dir()).unwrap().permissions().mode();
        assert_eq!(dir_mode & 0o777, 0o700);
    }
}

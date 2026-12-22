// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Sealed local storage for one identity.
//!
//! Every secret the client keeps (the core checkpoint that holds the MLS chat
//! state, the contact directory, and, unless the host's key store holds them,
//! the ML-DSA-65 identity seeds) is sealed with XChaCha20-Poly1305 under a
//! 32-byte key. The key is stretched from a passphrase with Argon2id, or
//! derived with HKDF-SHA256 from a random key the host supplies. Only the
//! derivation's name, parameters, and salt are stored in the clear.
//!
//! Each sealed file binds its purpose label as associated data, so one file
//! can never be substituted for another. Writes go to a temporary file that is
//! fsynced and then renamed over the target, so a crash leaves either the old
//! or the new generation readable, never a torn one.

#[cfg(test)]
pub(crate) mod crash;
mod error;
mod key;
#[cfg(test)]
mod tests;

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use zeroize::Zeroizing;

use crate::directory;
use crate::identity::{HOST_IDENTITY_LABEL, IDENTITY_LABEL, MLS_IDENTITY_LABEL};

pub use error::VaultError;
use key::{Header, Secret};
pub use key::{KdfCost, KEY_LEN};

const HEADER_FILE: &str = "vault.json";
const LOCK_FILE: &str = "vault.lock";
const SEALED_SUFFIX: &str = ".sealed";
const TEMPORARY_SUFFIX: &str = ".tmp";
/// Present while an import into the vault is unfinished; see
/// [`crate::client::import`].
pub(crate) const IMPORT_LABEL: &str = "import";
/// Everything creating an identity seals.
const FIRST_LABELS: [&str; 4] = [
    IDENTITY_LABEL,
    MLS_IDENTITY_LABEL,
    HOST_IDENTITY_LABEL,
    directory::LABEL,
];
const SEALED_MAGIC: &[u8; 4] = b"PGV2";
const NONCE_LEN: usize = 24;
/// Threads that write new files at once. Each fsync waits for the drive, so
/// one message to several devices would otherwise wait once for each.
const MAX_WRITERS: usize = 8;
/// Domain separation for every sealed file's associated data.
const AAD_PREFIX: &str = "pigeon-cli.vault.v2:";

pub struct Vault {
    dir: PathBuf,
    key: Zeroizing<[u8; KEY_LEN]>,
    /// Held for the life of the vault; the OS releases the lock if we crash.
    _lock: File,
}

/// A vault an unfinished import filled, and that import's id.
pub(crate) struct StagedImport {
    pub(crate) vault: Vault,
    pub(crate) import_id: Vec<u8>,
}

/// What a storage directory holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Contents {
    /// Nothing, or what a `create` that a crash cut short left: only what
    /// creating an identity writes, and not all of it. No caller was handed
    /// that identity, so replacing it loses nothing.
    Unused,
    /// An import that did not finish. It may hold the only copy of the state.
    Importing,
    /// An identity someone uses.
    InUse,
}

impl Vault {
    /// Whether `dir` holds a vault to open. What a `create` that a crash cut
    /// short left behind is not one, and [`Vault::create`] replaces it. An
    /// unfinished import is not one either until the import is run again.
    pub fn exists(dir: &Path) -> bool {
        dir.join(HEADER_FILE).is_file()
            && !matches!(contents(dir), Ok(Contents::Unused | Contents::Importing))
    }

    pub(crate) fn contents(&self) -> Result<Contents, VaultError> {
        Ok(contents(&self.dir)?)
    }

    /// Creates a fresh vault. Fails if one already exists so an identity is
    /// never silently replaced.
    pub fn create(dir: &Path, passphrase: &str, cost: KdfCost) -> Result<Self, VaultError> {
        Self::create_sealed(dir, Secret::Passphrase(passphrase), cost)
    }

    /// Creates a fresh vault sealed under `key`, 32 random bytes the host
    /// keeps in its platform key store.
    pub fn create_with_key(dir: &Path, key: &[u8; KEY_LEN]) -> Result<Self, VaultError> {
        Self::create_sealed(dir, Secret::HostKey(key), KdfCost::default())
    }

    /// Opens an existing vault. The passphrase is checked by the caller's first
    /// `open` of a sealed file (AEAD failure means a wrong passphrase).
    pub fn open(dir: &Path, passphrase: &str) -> Result<Self, VaultError> {
        Self::open_sealed(dir, Secret::Passphrase(passphrase))
    }

    /// Opens a vault made by [`Vault::create_with_key`]. A wrong key shows
    /// at the first `load`, as for [`Vault::open`].
    pub fn open_with_key(dir: &Path, key: &[u8; KEY_LEN]) -> Result<Self, VaultError> {
        Self::open_sealed(dir, Secret::HostKey(key))
    }

    fn create_sealed(dir: &Path, secret: Secret, cost: KdfCost) -> Result<Self, VaultError> {
        create_private_dir(dir)?;
        require_unused(dir)?;
        let lock = acquire_lock(dir)?;
        require_unused(dir)?;
        for label in FIRST_LABELS {
            remove_if_there(&sealed_path(dir, label))?;
        }
        Self::initialize(dir, lock, secret, cost)
    }

    fn open_sealed(dir: &Path, secret: Secret) -> Result<Self, VaultError> {
        if !dir.join(HEADER_FILE).is_file() {
            return Err(VaultError::NotInitialized);
        }
        let lock = acquire_lock(dir)?;
        if contents(dir)? == Contents::Importing {
            return Err(VaultError::ImportUnfinished);
        }
        Self::unlock(dir, lock, secret)
    }

    /// Makes an empty vault for an import, discarding what an earlier attempt
    /// staged. Only for a caller that knows the state being imported is still
    /// whole where it came from. The vault stays closed to [`Vault::open`]
    /// until [`Vault::finish_import`].
    pub(crate) fn stage_import(
        dir: &Path,
        key: &[u8; KEY_LEN],
        import_id: &[u8],
    ) -> Result<Self, VaultError> {
        create_private_dir(dir)?;
        let lock = acquire_lock(dir)?;
        if contents(dir)? == Contents::InUse {
            return Err(VaultError::AlreadyExists);
        }
        // The marker goes last and comes back first, so a crash never leaves
        // a half-staged vault that looks like one in use.
        for label in sealed_labels(dir)? {
            if label != IMPORT_LABEL {
                remove_if_there(&sealed_path(dir, &label))?;
            }
        }
        let vault = Self::initialize(dir, lock, Secret::HostKey(key), KdfCost::default())?;
        vault.store(IMPORT_LABEL, import_id)?;
        Ok(vault)
    }

    /// The unfinished import in `dir`, if any.
    pub(crate) fn staged_import(
        dir: &Path,
        key: &[u8; KEY_LEN],
    ) -> Result<Option<StagedImport>, VaultError> {
        if !dir.is_dir() || contents(dir)? != Contents::Importing {
            return Ok(None);
        }
        let lock = acquire_lock(dir)?;
        let vault = Self::unlock(dir, lock, Secret::HostKey(key))?;
        let import_id = vault
            .load(IMPORT_LABEL)?
            .ok_or(VaultError::Corrupt("import marker"))?
            .to_vec();
        Ok(Some(StagedImport { vault, import_id }))
    }

    /// Turns a staged import into an ordinary vault.
    pub(crate) fn finish_import(&self) -> Result<(), VaultError> {
        remove_if_there(&self.path(IMPORT_LABEL))?;
        Ok(sync_dir(&self.dir)?)
    }

    /// Deletes the vault in `dir` and everything sealed in it, for a user who
    /// erases their identity. The header goes first: without its salt nobody
    /// can derive the sealing key again. A crash part way leaves a directory
    /// that nothing opens and `create` refuses; erasing again finishes it.
    pub fn erase(dir: &Path) -> Result<(), VaultError> {
        if !dir.is_dir() {
            return Ok(());
        }
        let _lock = acquire_lock(dir)?;
        remove_if_there(&dir.join(HEADER_FILE))?;
        sync_dir(dir)?;
        for entry in fs::read_dir(dir)? {
            let path = entry?.path();
            let name = path.to_string_lossy();
            if name.ends_with(SEALED_SUFFIX) || name.ends_with(TEMPORARY_SUFFIX) {
                remove_if_there(&path)?;
            }
        }
        Ok(sync_dir(dir)?)
    }

    fn initialize(
        dir: &Path,
        lock: File,
        secret: Secret,
        cost: KdfCost,
    ) -> Result<Self, VaultError> {
        let header = Header::fresh(secret, cost)?;
        let key = header.derive(secret)?;
        write_atomic(&dir.join(HEADER_FILE), &header.encode()?)?;
        Ok(Self {
            dir: dir.to_path_buf(),
            key,
            _lock: lock,
        })
    }

    fn unlock(dir: &Path, lock: File, secret: Secret) -> Result<Self, VaultError> {
        let header = Header::parse(&fs::read(dir.join(HEADER_FILE))?)?;
        Ok(Self {
            dir: dir.to_path_buf(),
            key: header.derive(secret)?,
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
        #[cfg(test)]
        crash::step()?;
        let sealed = self.seal(label, plaintext)?;
        write_atomic(&self.path(label), &sealed)
    }

    /// Seals each plaintext under a label nothing uses yet, and returns once all
    /// of them are durable. A crash can leave some of the files, or part of
    /// one, so the caller names them in a file it stores afterwards.
    pub(crate) fn store_new(
        &self,
        files: &[(String, Zeroizing<Vec<u8>>)],
    ) -> Result<(), VaultError> {
        if files.is_empty() {
            return Ok(());
        }
        #[cfg(test)]
        if let Some(whole) = files.iter().position(|_| crash::step().is_err()) {
            for (index, (label, plaintext)) in files[..=whole].iter().enumerate() {
                let sealed = self.seal(label, plaintext)?;
                let length = if index == whole { 40 } else { sealed.len() };
                write_synced(&self.path(label), &sealed[..length])?;
            }
            return Err(crash::error());
        }
        std::thread::scope(|scope| {
            let writers: Vec<_> = files
                .chunks(files.len().div_ceil(MAX_WRITERS))
                .map(|files| {
                    scope.spawn(move || {
                        files.iter().try_for_each(|(label, plaintext)| {
                            write_synced(&self.path(label), &self.seal(label, plaintext)?)?;
                            Ok::<_, VaultError>(())
                        })
                    })
                })
                .collect();
            writers
                .into_iter()
                .try_for_each(|writer| writer.join().expect("a vault writer does not panic"))
        })?;
        Ok(sync_dir(&self.dir)?)
    }

    /// Deletes `<label>.sealed` if it exists. A crash can bring it back.
    pub(crate) fn remove(&self, label: &str) -> Result<(), VaultError> {
        #[cfg(test)]
        crash::step()?;
        Ok(remove_if_there(&self.path(label))?)
    }

    pub(crate) fn labels(&self) -> Result<Vec<String>, VaultError> {
        Ok(sealed_labels(&self.dir)?)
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

fn sealed_path(dir: &Path, label: &str) -> PathBuf {
    dir.join(format!("{label}{SEALED_SUFFIX}"))
}

fn sealed_labels(dir: &Path) -> std::io::Result<Vec<String>> {
    let mut labels = Vec::new();
    for entry in fs::read_dir(dir)? {
        let name = entry?.file_name().to_string_lossy().into_owned();
        if let Some(label) = name.strip_suffix(SEALED_SUFFIX) {
            labels.push(label.to_owned());
        }
    }
    Ok(labels)
}

fn contents(dir: &Path) -> std::io::Result<Contents> {
    let sealed = sealed_labels(dir)?;
    let has = |wanted: &str| sealed.iter().any(|label| label == wanted);
    if has(IMPORT_LABEL) {
        return Ok(Contents::Importing);
    }
    let only_first = sealed
        .iter()
        .all(|label| FIRST_LABELS.contains(&label.as_str()));
    let identity = has(IDENTITY_LABEL) || has(HOST_IDENTITY_LABEL);
    if only_first && !(identity && has(directory::LABEL)) {
        Ok(Contents::Unused)
    } else {
        Ok(Contents::InUse)
    }
}

fn require_unused(dir: &Path) -> Result<(), VaultError> {
    match contents(dir)? {
        Contents::Unused => Ok(()),
        Contents::Importing => Err(VaultError::ImportUnfinished),
        Contents::InUse => Err(VaultError::AlreadyExists),
    }
}

fn remove_if_there(path: &Path) -> std::io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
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
    write_synced(tmp, bytes)?;
    fs::rename(tmp, target)?;
    target.parent().map_or(Ok(()), sync_dir)
}

/// Writes `bytes` to `path` (owner-only) and fsyncs the file, not its directory.
fn write_synced(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut options = OpenOptions::new();
    options.create(true).truncate(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

/// Makes renames and deletions in `dir` durable.
fn sync_dir(dir: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    File::open(dir)?.sync_all()?;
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

// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! The device spool: relay envelopes taken into custody by a process that
//! cannot open the vault, such as an iOS notification service extension,
//! waiting for the client to apply them.
//!
//! Custody passes relay, spool, core, host, and no holder deletes its copy
//! before the next one has made its own durable. [`Spool::store`] returns only
//! once the envelope is on stable storage, so the drainer may then ack the
//! relay; [`Client::receive_spool`](crate::client::Client::receive_spool)
//! removes an entry only after the core has consumed it.
//!
//! The format is the app's `MailboxSpool`: one file per envelope, named
//! `<15-digit stamp>-<sha256 hex>.envelope`, so a name sorts oldest first and
//! storing the same envelope twice keeps one file. The stamp is the time in
//! ms, or one more than the highest stamp there when that is later, so
//! envelopes stored in one ms or after the clock steps back keep their order. Writes go through a
//! `.tmp` file that is never an entry.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use sha2::{Digest, Sha256};

use crate::client::now_ms;
use crate::vault::write_durably;

const EXTENSION: &str = "envelope";
const TEMP_EXTENSION: &str = "tmp";
/// A temp file this old belongs to a write that died; no live write takes
/// this long.
const STALE_TEMP: Duration = Duration::from_secs(3600);

pub struct Spool {
    dir: PathBuf,
}

#[derive(Debug)]
pub struct SpoolEntry {
    path: PathBuf,
    /// The relay envelope's ciphertext, base64-decoded.
    pub envelope: Vec<u8>,
}

#[derive(Debug)]
pub enum SpoolError {
    /// The spool holds [`Spool::MAX_ENTRIES`] entries or
    /// [`Spool::MAX_BYTES`] bytes. Leave the envelope on the relay.
    Full,
    /// The envelope is over [`Spool::MAX_ENTRY_BYTES`].
    TooLarge,
    Io(io::Error),
}

impl std::fmt::Display for SpoolError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Full => {
                f.write_str("the spool is full; open the app so it applies what the spool holds")
            }
            Self::TooLarge => f.write_str("the envelope is larger than a spool entry may be"),
            Self::Io(error) => write!(f, "spool storage error: {error}"),
        }
    }
}

impl std::error::Error for SpoolError {}

impl From<io::Error> for SpoolError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl Spool {
    pub const MAX_ENTRIES: usize = 2_000;
    pub const MAX_BYTES: u64 = 64 * 1024 * 1024;
    pub const MAX_ENTRY_BYTES: usize = 512 * 1024;

    pub fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Stores one envelope. Returns only once the file and its directory
    /// entry are on stable storage. An envelope already here is not stored
    /// again. A missing directory is refused, not made, so a drain that
    /// outlives the host turning background delivery off acks nothing more.
    ///
    /// What one caller stores comes back in the order it stored it, whatever
    /// the clock does and whatever else is stored meanwhile: each stamp is
    /// above every stamp the caller can see, its own earlier ones included.
    pub fn store(&self, envelope: &[u8]) -> Result<(), SpoolError> {
        self.store_at(now_ms(), envelope)
    }

    fn store_at(&self, now: i64, envelope: &[u8]) -> Result<(), SpoolError> {
        if envelope.len() > Self::MAX_ENTRY_BYTES {
            return Err(SpoolError::TooLarge);
        }
        let digest = hex::encode(Sha256::digest(envelope));
        let suffix = format!("-{digest}.{EXTENSION}");
        let mut count = 0;
        let mut bytes = 0;
        let mut stamp = u64::try_from(now).unwrap_or_default();
        for (path, size) in self.entry_paths()? {
            if file_name(&path).ends_with(&suffix) {
                return Ok(());
            }
            stamp = stamp.max(stamp_of(&path).map_or(0, |taken| taken + 1));
            count += 1;
            bytes += size;
        }
        if count >= Self::MAX_ENTRIES || bytes + envelope.len() as u64 > Self::MAX_BYTES {
            return Err(SpoolError::Full);
        }
        self.remove_stale_temps()?;
        let target = self.dir.join(format!("{stamp:015}{suffix}"));
        let tmp = self.dir.join(format!(".{}.{TEMP_EXTENSION}", random_hex()));
        write_durably(&tmp, &target, envelope).map_err(|error| {
            let _ = fs::remove_file(&tmp);
            SpoolError::Io(error)
        })
    }

    /// Every stored envelope, oldest first. An entry removed while this
    /// reads is left out.
    pub fn entries(&self) -> io::Result<Vec<SpoolEntry>> {
        let mut entries = Vec::new();
        for (path, _) in self.entry_paths()? {
            match fs::read(&path) {
                Ok(envelope) => entries.push(SpoolEntry { path, envelope }),
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error),
            }
        }
        Ok(entries)
    }

    /// Deletes an entry the core has consumed. Returns once the deletion is
    /// on stable storage.
    pub fn remove(&self, entry: SpoolEntry) -> io::Result<()> {
        match fs::remove_file(&entry.path) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
            _ => {}
        }
        fs::File::open(&self.dir)?.sync_all()
    }

    /// Entry files and their sizes, sorted by name, which is oldest first.
    fn entry_paths(&self) -> io::Result<Vec<(PathBuf, u64)>> {
        let listing = match fs::read_dir(&self.dir) {
            Ok(listing) => listing,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error),
        };
        let mut entries = Vec::new();
        for item in listing {
            let item = item?;
            let path = item.path();
            if path
                .extension()
                .is_some_and(|extension| extension == EXTENSION)
            {
                entries.push((path, item.metadata()?.len()));
            }
        }
        entries.sort();
        Ok(entries)
    }

    fn remove_stale_temps(&self) -> io::Result<()> {
        let now = SystemTime::now();
        for item in fs::read_dir(&self.dir)? {
            let item = item?;
            let path = item.path();
            let stale = path
                .extension()
                .is_some_and(|extension| extension == TEMP_EXTENSION)
                && item.metadata()?.modified().is_ok_and(|modified| {
                    now.duration_since(modified).unwrap_or_default() > STALE_TEMP
                });
            if stale {
                let _ = fs::remove_file(path);
            }
        }
        Ok(())
    }
}

fn file_name(path: &Path) -> &str {
    path.file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default()
}

/// The 15-digit stamp an entry's name starts with.
fn stamp_of(path: &Path) -> Option<u64> {
    let (stamp, _) = file_name(path).split_once('-')?;
    (stamp.len() == 15).then(|| stamp.parse().ok())?
}

fn random_hex() -> String {
    let mut bytes = [0u8; 16];
    getrandom::getrandom(&mut bytes).expect("OS entropy source failed");
    hex::encode(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(spool: &Spool) -> Vec<String> {
        spool
            .entries()
            .unwrap()
            .iter()
            .map(|entry| file_name(&entry.path).to_owned())
            .collect()
    }

    #[test]
    fn a_stored_envelope_survives_a_new_spool_on_the_same_directory() {
        let dir = tempfile::tempdir().unwrap();
        Spool::new(dir.path().to_path_buf())
            .store(b"sealed")
            .unwrap();

        let entries = Spool::new(dir.path().to_path_buf()).entries().unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].envelope, b"sealed");
        let name = file_name(&entries[0].path);
        let digest = hex::encode(Sha256::digest(b"sealed"));
        assert_eq!(name.len(), 15 + 1 + 64 + 1 + EXTENSION.len());
        assert!(name[..15].bytes().all(|byte| byte.is_ascii_digit()));
        assert_eq!(&name[15..], format!("-{digest}.envelope"));
    }

    #[test]
    fn storing_the_same_envelope_twice_keeps_one_entry() {
        let dir = tempfile::tempdir().unwrap();
        let spool = Spool::new(dir.path().to_path_buf());
        spool.store(b"one").unwrap();
        std::thread::sleep(Duration::from_millis(2));
        spool.store(b"one").unwrap();
        assert_eq!(spool.entries().unwrap().len(), 1);
    }

    #[test]
    fn entries_come_back_oldest_first() {
        let dir = tempfile::tempdir().unwrap();
        let spool = Spool::new(dir.path().to_path_buf());
        for envelope in [b"zz-first".as_slice(), b"aa-second", b"mm-third"] {
            spool.store(envelope).unwrap();
        }
        let envelopes: Vec<_> = spool
            .entries()
            .unwrap()
            .into_iter()
            .map(|entry| entry.envelope)
            .collect();
        assert_eq!(
            envelopes,
            [
                b"zz-first".to_vec(),
                b"aa-second".to_vec(),
                b"mm-third".to_vec()
            ]
        );
    }

    #[test]
    fn entries_keep_their_order_when_the_clock_stands_still_or_steps_back() {
        let dir = tempfile::tempdir().unwrap();
        let (one, other) = (
            Spool::new(dir.path().to_path_buf()),
            Spool::new(dir.path().to_path_buf()),
        );
        let stored: Vec<Vec<u8>> = (0..12u8).map(|index| vec![index]).collect();
        for (index, envelope) in stored.iter().enumerate() {
            let now = if index < 8 { 5_000 } else { 1_000 };
            let spool = if index % 2 == 0 { &one } else { &other };
            spool.store_at(now, envelope).unwrap();
        }
        let read = |spool: &Spool| -> Vec<Vec<u8>> {
            let entries = spool.entries().unwrap();
            entries.into_iter().map(|entry| entry.envelope).collect()
        };
        assert_eq!(read(&one), stored);
        assert_eq!(&names(&one)[0][..15], "000000000005000");
        assert_eq!(&names(&one)[11][..15], "000000000005011");

        one.store_at(9_000, b"later").unwrap();
        assert_eq!(&names(&one)[12][..15], "000000000009000");
    }

    /// Fills `dir` with `count` entries of `size` bytes, as earlier drains
    /// would have.
    fn fill(dir: &Path, count: usize, size: usize) {
        for index in 0..count {
            let name = format!("{index:015}-{:064x}.{EXTENSION}", index);
            fs::write(dir.join(name), vec![0u8; size]).unwrap();
        }
    }

    #[test]
    fn a_spool_at_its_byte_limit_refuses_without_writing() {
        let dir = tempfile::tempdir().unwrap();
        let spool = Spool::new(dir.path().to_path_buf());
        let fit = (Spool::MAX_BYTES / Spool::MAX_ENTRY_BYTES as u64) as usize;
        fill(dir.path(), fit, Spool::MAX_ENTRY_BYTES);
        assert!(matches!(spool.store(b"one more"), Err(SpoolError::Full)));
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), fit);
    }

    #[test]
    fn a_spool_at_its_entry_limit_refuses_without_writing() {
        let dir = tempfile::tempdir().unwrap();
        let spool = Spool::new(dir.path().to_path_buf());
        fill(dir.path(), Spool::MAX_ENTRIES - 1, 1);
        spool.store(b"the last that fits").unwrap();
        assert!(matches!(spool.store(b"one more"), Err(SpoolError::Full)));
        assert_eq!(
            fs::read_dir(dir.path()).unwrap().count(),
            Spool::MAX_ENTRIES
        );
    }

    #[test]
    fn an_envelope_over_the_entry_limit_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let spool = Spool::new(dir.path().to_path_buf());
        let oversized = vec![0u8; Spool::MAX_ENTRY_BYTES + 1];
        assert!(matches!(spool.store(&oversized), Err(SpoolError::TooLarge)));
        spool.store(&oversized[1..]).unwrap();
    }

    #[test]
    fn a_leftover_temp_file_is_never_an_entry() {
        let dir = tempfile::tempdir().unwrap();
        let spool = Spool::new(dir.path().to_path_buf());
        fs::write(dir.path().join(".abandoned.tmp"), b"half").unwrap();
        fs::write(dir.path().join(".writing.tmp"), b"half").unwrap();
        fs::write(dir.path().join("note.txt"), b"not mine").unwrap();
        fs::File::options()
            .write(true)
            .open(dir.path().join(".abandoned.tmp"))
            .unwrap()
            .set_modified(SystemTime::now() - STALE_TEMP * 2)
            .unwrap();
        assert!(spool.entries().unwrap().is_empty());

        spool.store(b"whole").unwrap();
        assert_eq!(names(&spool).len(), 1);
        assert!(!dir.path().join(".abandoned.tmp").exists());
        assert!(dir.path().join(".writing.tmp").exists());
    }

    #[test]
    fn a_removed_entry_is_gone_after_reopening() {
        let dir = tempfile::tempdir().unwrap();
        let spool = Spool::new(dir.path().to_path_buf());
        spool.store(b"keep").unwrap();
        spool.store(b"drop").unwrap();
        let entry = spool
            .entries()
            .unwrap()
            .into_iter()
            .find(|entry| entry.envelope == b"drop")
            .unwrap();
        spool.remove(entry).unwrap();
        let left = Spool::new(dir.path().to_path_buf()).entries().unwrap();
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].envelope, b"keep");
    }

    #[test]
    fn a_missing_directory_refuses_to_store_and_is_not_made() {
        let dir = tempfile::tempdir().unwrap();
        let removed = dir.path().join("removed");
        assert!(matches!(
            Spool::new(removed.clone()).store(b"sealed"),
            Err(SpoolError::Io(error)) if error.kind() == io::ErrorKind::NotFound
        ));
        assert!(!removed.exists());
    }

    #[test]
    fn an_empty_or_missing_directory_has_no_entries() {
        let dir = tempfile::tempdir().unwrap();
        assert!(
            Spool::new(dir.path().join("absent"))
                .entries()
                .unwrap()
                .is_empty()
        );
    }
}

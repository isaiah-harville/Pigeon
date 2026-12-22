// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Durable writes, and the few threads that wait for them.

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::Path;

use super::VaultError;

/// Threads that read or write files at once. Opening a client reads a file for
/// each chat, and each file written waits for the drive.
const MAX_THREADS: usize = 8;

/// Runs `work` on every item, on a few threads, and returns the results in
/// order.
pub(super) fn in_parallel<T: Sync, R: Send>(
    items: &[T],
    work: impl Fn(&T) -> Result<R, VaultError> + Sync,
) -> Result<Vec<R>, VaultError> {
    let size = items.len().div_ceil(MAX_THREADS).max(1);
    std::thread::scope(|scope| {
        let threads: Vec<_> = items
            .chunks(size)
            .map(|items| scope.spawn(|| items.iter().map(&work).collect::<Result<Vec<_>, _>>()))
            .collect();
        let mut results = Vec::with_capacity(items.len());
        for thread in threads {
            results.append(&mut thread.join().expect("a vault thread does not panic")?);
        }
        Ok(results)
    })
}

pub(super) fn remove_if_there(path: &Path) -> std::io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// Writes `bytes` to a sibling temp file, fsyncs it, renames it over `path`,
/// then fsyncs the directory so the rename itself is durable.
pub(super) fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), VaultError> {
    #[cfg(test)]
    super::crash::step()?;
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
pub(super) fn write_synced(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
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
pub(super) fn sync_dir(dir: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    File::open(dir)?.sync_all()?;
    Ok(())
}

//! Restore (docs/RESTORE_PROTOCOL.md).
//!
//! 1. Decrypt + validate the manifest with the master key.
//! 2. For each chunk not yet written: download, check ciphertext SHA-256,
//!    decrypt (AEAD tag binds asset/version/index/length), check plaintext
//!    SHA-256, write at its offset into a temp file, fsync, record progress.
//! 3. Stream-hash the whole temp file and compare with the original SHA-256.
//! 4. Only then rename to the final, non-colliding name and restore mtime.
//!
//! Memory use is one chunk. A restore is never reported successful unless the
//! final hash matches.

mod progress;

use std::fs::{self, OpenOptions};
use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use tv_chunker::{open_chunk, ChunkBinding};
use tv_core::{Error, Result};
use tv_crypto::SecretKey;
use tv_manifest::{open_manifest, Manifest};
use tv_storage::{ObjectKey, RemoteLocator, StorageProvider};

pub use progress::{DbProgress, MemoryProgress, RestoreProgress};

/// Margin of free space kept on the restore destination (32 MiB).
pub const RESTORE_FREE_MARGIN: u64 = 32 * 1024 * 1024;

/// Where to find each chunk object at the source.
pub type ChunkLocator<'a> = dyn Fn(u64) -> Result<RemoteLocator> + 'a;

/// Locate chunks by logical key (no database needed).
pub fn locate_by_key<'a>(
    storage: &'a dyn StorageProvider,
    m: &'a Manifest,
) -> impl Fn(u64) -> Result<RemoteLocator> + 'a {
    move |index| {
        storage
            .locate(&ObjectKey::Chunk {
                version_id: m.version_id,
                index,
            })?
            .ok_or_else(|| {
                Error::storage(
                    tv_core::StorageErrorKind::NotFound,
                    format!("chunk {index} missing at destination"),
                )
            })
    }
}

pub fn binding_for(m: &Manifest, index: u64, len: u64) -> ChunkBinding {
    ChunkBinding {
        asset_id: m.asset_id,
        version_id: m.version_id,
        chunk_index: index,
        plaintext_len: len,
        key_version: m.key_version,
    }
}

/// Download, verify and decrypt one chunk.
pub fn fetch_chunk(
    storage: &dyn StorageProvider,
    locator: &RemoteLocator,
    m: &Manifest,
    dek: &SecretKey,
    index: u64,
) -> Result<Vec<u8>> {
    let e = m
        .chunks
        .get(index as usize)
        .ok_or_else(|| Error::Corrupt(format!("no chunk {index} in manifest")))?;
    let ct = tv_core::parse_hex32(&e.ciphertext_sha256)?;
    let pt = tv_core::parse_hex32(&e.plaintext_sha256)?;
    let obj = storage.get_object(locator)?;
    open_chunk(
        dek,
        &binding_for(m, index, e.len),
        obj,
        Some(&ct),
        Some(&pt),
    )
}

/// Verify every chunk end to end (download + decrypt + hash chain) without
/// writing anything. Used by the backup engine before marking a job complete
/// and by integrity audits. Returns the per-chunk failures (empty = intact).
pub fn verify_version_end_to_end(
    storage: &dyn StorageProvider,
    m: &Manifest,
    dek: &SecretKey,
    locate: &ChunkLocator,
) -> Result<Vec<(u64, Error)>> {
    let mut hasher = tv_hasher::StreamHasher::new();
    let mut failures = Vec::new();
    for c in &m.chunks {
        match locate(c.index).and_then(|l| fetch_chunk(storage, &l, m, dek, c.index)) {
            Ok(pt) => hasher.update(&pt),
            Err(
                e @ Error::Storage {
                    kind: tv_core::StorageErrorKind::Unavailable,
                    ..
                },
            ) => return Err(e),
            Err(e) => failures.push((c.index, e)),
        }
    }
    if failures.is_empty() {
        let h = hasher.finalize();
        if h != m.sha256_bytes()? {
            return Err(Error::Integrity(
                "reassembled content does not match original SHA-256".into(),
            ));
        }
    }
    Ok(failures)
}

pub struct RestoredFile {
    pub path: PathBuf,
    pub size: u64,
    pub sha256: String,
}

/// Pick a non-existing path for the restored file: `name`, then
/// `stem (restored 1).ext`, `stem (restored 2).ext`, … Never overwrites.
pub fn unique_destination(dir: &Path, name: &str) -> PathBuf {
    let candidate = dir.join(name);
    if !candidate.exists() {
        return candidate;
    }
    let (stem, ext) = match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i..]),
        _ => (name, ""),
    };
    (1..)
        .map(|n| dir.join(format!("{stem} (restored {n}){ext}")))
        .find(|p| !p.exists())
        .unwrap()
}

pub struct RestoreRequest<'a> {
    pub storage: &'a dyn StorageProvider,
    pub manifest_object: &'a [u8],
    pub master_key: &'a SecretKey,
    pub dest_dir: &'a Path,
    pub temp_path: &'a Path,
    pub locate: &'a ChunkLocator<'a>,
    /// Checked between chunks; returning true stops with `Interrupted`.
    pub should_stop: &'a dyn Fn() -> bool,
    /// Name to restore as (dedup versions share content but not names).
    pub file_name: Option<&'a str>,
}

/// Restore one file version. Resumable through `progress`.
pub fn restore_version(
    req: &RestoreRequest,
    progress: &mut dyn RestoreProgress,
) -> Result<RestoredFile> {
    let opened = open_manifest(req.manifest_object, req.master_key)?;
    let m = &opened.manifest;
    fs::create_dir_all(req.dest_dir)?;

    let mut done = progress.done_indices()?;
    if !done.is_empty() && !req.temp_path.exists() {
        // Progress says chunks are written but the temp file is gone: start over.
        progress.reset()?;
        done.clear();
    }

    // Capacity check before downloading anything.
    let remaining: u64 = m
        .chunks
        .iter()
        .filter(|c| !done.contains(&c.index))
        .map(|c| c.len)
        .sum();
    if let Ok(free) = fs2::available_space(req.dest_dir) {
        if free < remaining + RESTORE_FREE_MARGIN {
            return Err(Error::LocalDiskFull(format!(
                "restore needs {} more bytes, only {free} available",
                remaining + RESTORE_FREE_MARGIN
            )));
        }
    }

    let mut f = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(req.temp_path)?;
    if f.metadata()?.len() != m.file_size {
        f.set_len(m.file_size)?; // sparse pre-size; positions are fixed by offset
    }

    for c in &m.chunks {
        if done.contains(&c.index) {
            continue;
        }
        if (req.should_stop)() {
            return Err(Error::Interrupted("restore paused".into()));
        }
        let loc = (req.locate)(c.index)?;
        let pt = fetch_chunk(req.storage, &loc, m, &opened.dek, c.index)?;
        f.seek(SeekFrom::Start(c.offset))?;
        f.write_all(&pt)?;
        f.sync_data()?; // bytes durable BEFORE we record progress
        progress.mark_done(c.index)?;
        tv_core::fault::checkpoint("restore_chunk_written");
    }
    f.sync_all()?;
    drop(f);

    progress.verifying()?;
    let (h, size) = tv_hasher::sha256_file(req.temp_path)?;
    if size != m.file_size || h != m.sha256_bytes()? {
        // Never keep or report a mismatching restore. Start over next time.
        let _ = fs::remove_file(req.temp_path);
        progress.reset()?;
        return Err(Error::Integrity(
            "restored file does not match original SHA-256".into(),
        ));
    }

    let name = match req.file_name {
        Some(n) => {
            tv_manifest::validate_file_name(n)?;
            n
        }
        None => m.original_name.as_str(),
    };
    let final_path = unique_destination(req.dest_dir, name);
    fs::rename(req.temp_path, &final_path)?;
    if let Some(ns) = m.source_mtime_unix_ns {
        let ft = filetime::FileTime::from_unix_time(
            ns.div_euclid(1_000_000_000),
            ns.rem_euclid(1_000_000_000) as u32,
        );
        let _ = filetime::set_file_mtime(&final_path, ft); // best effort; content already verified
    }
    #[cfg(unix)]
    if let Ok(d) = fs::File::open(req.dest_dir) {
        let _ = d.sync_all();
    }
    Ok(RestoredFile {
        path: final_path,
        size,
        sha256: tv_core::hex32(&h),
    })
}

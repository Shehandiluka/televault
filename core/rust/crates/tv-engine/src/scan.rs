//! Incremental scanner. Detects new and changed files by (size, mtime) and
//! confirms changes by SHA-256. Creates versions and backup jobs.
//! Deleted source files are only marked missing — backups are never removed.

use std::collections::HashSet;
use std::path::Path;
use std::time::UNIX_EPOCH;

use tv_core::time::now_rfc3339;
use tv_core::{AssetId, Error, Result, VersionId};
use tv_crypto::keyring::new_wrapped_dek;
use tv_queue::{AssetRow, FileIndexRow, VersionRow};

use crate::{media_type_for, Vault};

#[derive(Debug, Default, Clone, serde::Serialize)]
pub struct ScanReport {
    pub files_seen: u64,
    pub unchanged: u64,
    pub new_versions: u64,
    pub deduplicated: u64,
    pub skipped_unstable: u64,
    pub marked_missing: u64,
    pub errors: Vec<String>,
}

/// Names TeleVault itself writes; never back these up.
fn is_internal(name: &str) -> bool {
    name.starts_with(".televault-restore-")
        || name.contains(".tmp-")
        || name == "televault-target.json"
}

fn mtime_ns(m: &std::fs::Metadata) -> i64 {
    m.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos() as i64)
        .unwrap_or(0)
}

impl Vault {
    pub fn scan(&mut self, root: &Path) -> Result<ScanReport> {
        let root = std::fs::canonicalize(root)?;
        let root_s = root.to_string_lossy().to_string();
        let mut rep = ScanReport::default();
        let mut seen = HashSet::new();

        let targets = self.db.targets(true)?;
        if targets.is_empty() {
            return Err(Error::InvalidInput(
                "add at least one storage target before scanning".into(),
            ));
        }
        // One chunk layout per version, valid for every enabled target.
        let chunk_size = targets
            .iter()
            .map(|t| {
                let caps = tv_storage::StorageCapabilities {
                    max_object_size: t.max_object_size,
                    preferred_chunk_size: t.chunk_size,
                    atomic_replace: true,
                };
                tv_storage::effective_chunk_size(t.chunk_size, &caps)
            })
            .min()
            .unwrap();
        let key_version = self.db.active_key_version()?;

        for entry in walkdir::WalkDir::new(&root).follow_links(false) {
            let entry = match entry {
                Ok(e) => e,
                Err(e) => {
                    rep.errors.push(format!("walk: {e}"));
                    continue;
                }
            };
            if !entry.file_type().is_file() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().to_string();
            if is_internal(&name) {
                continue;
            }
            let rel = entry
                .path()
                .strip_prefix(&root)
                .unwrap()
                .components()
                .map(|c| c.as_os_str().to_string_lossy())
                .collect::<Vec<_>>()
                .join("/");
            rep.files_seen += 1;
            seen.insert(rel.clone());
            if let Err(e) = self.scan_one(
                &root_s,
                entry.path(),
                &rel,
                &name,
                chunk_size,
                key_version,
                &mut rep,
            ) {
                rep.errors.push(format!("{rel}: {}", e.code().as_str()));
            }
        }
        rep.marked_missing = self.db.file_index_mark_missing(&root_s, &seen)?;
        Ok(rep)
    }

    #[allow(clippy::too_many_arguments)]
    fn scan_one(
        &mut self,
        root: &str,
        path: &Path,
        rel: &str,
        name: &str,
        chunk_size: u64,
        key_version: u32,
        rep: &mut ScanReport,
    ) -> Result<()> {
        let meta = std::fs::metadata(path)?;
        let (size, mt) = (meta.len(), mtime_ns(&meta));
        let idx = self.db.file_index_get(root, rel)?;
        if let Some(i) = &idx {
            if i.size == size && i.mtime_ns == mt && i.last_sha256.is_some() {
                rep.unchanged += 1;
                if let Some(a) = i.asset_id {
                    if let Some(v) = self.db.latest_version(&a)? {
                        self.ensure_jobs(&v)?; // idempotent; covers newly added targets and crash gaps
                    }
                }
                return Ok(());
            }
        }

        let (sha, hashed_len) = tv_hasher::sha256_file(path)?;
        let meta2 = std::fs::metadata(path)?;
        if hashed_len != size || meta2.len() != size || mtime_ns(&meta2) != mt {
            rep.skipped_unstable += 1; // still being written; next scan picks it up
            return Ok(());
        }
        let sha_hex = tv_core::hex32(&sha);
        let abs = path.to_string_lossy().to_string();

        let asset_id = match idx.as_ref().and_then(|i| i.asset_id) {
            Some(a) => a,
            None => match self.find_asset_by_path(root, &abs)? {
                Some(a) => a,
                None => {
                    let (media, mime) = media_type_for(name);
                    let a = AssetRow {
                        id: AssetId::new(),
                        original_name: name.to_string(),
                        source_root: Some(root.to_string()),
                        source_path: Some(abs.clone()),
                        mime_type: mime.map(str::to_string),
                        media_type: media.to_string(),
                        deleted_at: None,
                    };
                    self.db.insert_asset(&a)?;
                    a.id
                }
            },
        };

        let latest = self.db.latest_version(&asset_id)?;
        let unchanged_content = latest
            .as_ref()
            .map(|v| v.sha256 == sha_hex && v.file_size == size)
            .unwrap_or(false);
        if !unchanged_content {
            let version_number = self.db.next_version_number(&asset_id)?;
            let vid = VersionId::new();
            let v = match self.db.find_content_version(&sha_hex, size)? {
                Some(canon) => {
                    rep.deduplicated += 1;
                    VersionRow {
                        id: vid,
                        asset_id,
                        version_number,
                        sha256: sha_hex.clone(),
                        file_size: size,
                        source_mtime_ns: Some(mt),
                        chunk_size: canon.chunk_size,
                        chunk_count: canon.chunk_count,
                        key_version: canon.key_version,
                        wrapped_dek: None,
                        dedup_of: Some(canon.id),
                        created_at: now_rfc3339(),
                    }
                }
                None => {
                    let (_dek, wrapped) = new_wrapped_dek(&self.mk, &vid, key_version)?;
                    VersionRow {
                        id: vid,
                        asset_id,
                        version_number,
                        sha256: sha_hex.clone(),
                        file_size: size,
                        source_mtime_ns: Some(mt),
                        chunk_size,
                        chunk_count: size.div_ceil(chunk_size),
                        key_version,
                        wrapped_dek: Some(wrapped.0.to_vec()),
                        dedup_of: None,
                        created_at: now_rfc3339(),
                    }
                }
            };
            self.db.insert_version(&v)?;
            self.ensure_jobs(&v)?;
            rep.new_versions += 1;
        } else {
            rep.unchanged += 1;
            self.ensure_jobs(latest.as_ref().unwrap())?;
        }

        self.db.file_index_upsert(&FileIndexRow {
            source_root: root.to_string(),
            relative_path: rel.to_string(),
            size,
            mtime_ns: mt,
            asset_id: Some(asset_id),
            last_sha256: Some(sha_hex),
        })
    }

    /// Make sure the content version has a backup job on every enabled target.
    pub(crate) fn ensure_jobs(&mut self, v: &VersionRow) -> Result<()> {
        let content = match v.dedup_of {
            Some(c) => self.db.version(&c)?,
            None => v.clone(),
        };
        for t in self.db.targets(true)? {
            self.db
                .create_backup_job(&content.id, &t.id, content.chunk_count)?;
        }
        Ok(())
    }

    fn find_asset_by_path(&self, root: &str, abs: &str) -> Result<Option<AssetId>> {
        self.db.asset_by_path(root, abs)
    }
}

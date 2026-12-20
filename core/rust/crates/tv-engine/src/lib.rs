//! TeleVault backup engine (Phase 1: local-first, no network).
//!
//! [`Vault`] is the unlocked engine: an open database, the master key in
//! memory (zeroized on drop), and the storage providers. It holds an
//! exclusive lock file so only one engine process works on a database at a
//! time (Phase 2: the Windows service is that process).

mod backup;
mod media;
mod recover;
mod restore;
mod scan;

use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use fs2::FileExt;
use serde::{Deserialize, Serialize};
use tv_core::{Error, JobId, Result, TargetId, VaultId};
use tv_crypto::keyring::VaultKeyHeader;
use tv_crypto::{KdfParams, SecretKey};
use tv_queue::{Db, JobStatus, TargetRow};
use tv_storage::{LocalFsProvider, StorageProvider};

pub use backup::{JobOutcome, PathStatus, RunReport};
pub use media::media_type_for;
pub use recover::{recover_from_local_target, recover_from_provider, RecoveryReport};
pub use scan::ScanReport;

#[derive(Debug, Default, Clone, Serialize)]
pub struct ImportReport {
    pub imported: u64,
    pub already_known: u64,
    pub failed: u64,
    pub last_error: Option<String>,
}
pub use tv_restore::RestoredFile;

#[derive(Serialize, Deserialize)]
struct LocalTargetConfig {
    path: PathBuf,
}

#[derive(Serialize, Deserialize)]
pub struct TelegramTargetConfig {
    pub chat_id: i64,
}

pub struct Vault {
    db: Db,
    mk: SecretKey,
    header: VaultKeyHeader,
    providers: HashMap<TargetId, Arc<dyn StorageProvider>>,
    stop: Arc<AtomicBool>,
    #[cfg_attr(not(feature = "telegram"), allow(dead_code))]
    work_dir: PathBuf,
    _lock: File,
}

fn work_dir(db_path: &Path) -> PathBuf {
    db_path
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."))
}

fn lock_db(db_path: &Path) -> Result<File> {
    let lock_path = db_path.with_extension("lock");
    let f = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&lock_path)?;
    f.try_lock_exclusive().map_err(|_| {
        Error::InvalidInput("another TeleVault engine is already using this database".into())
    })?;
    Ok(f)
}

impl Vault {
    /// Create a new vault database. Fails if one already exists.
    pub fn init(
        db_path: &Path,
        password: &[u8],
        params: KdfParams,
        allow_weak_kdf: bool,
    ) -> Result<Self> {
        let lock = lock_db(db_path)?;
        let db = Db::open(db_path)?;
        if db.vault()?.is_some() {
            return Err(Error::InvalidInput(
                "a vault already exists in this database".into(),
            ));
        }
        let (header, mk) = VaultKeyHeader::create(password, params, allow_weak_kdf)?;
        let json = String::from_utf8(header.to_json()?).expect("json is utf-8");
        db.insert_vault(&header.vault_id, header.protocol_version, &json)?;
        let salt = base64_decode(&header.salt)?;
        let wrapped = base64_decode(&header.wrapped_master_key)?;
        db.insert_master_key(
            header.key_version,
            &header.kdf,
            &serde_json::to_string(&header.kdf_params).unwrap(),
            &salt,
            &wrapped,
        )?;
        db.ensure_this_device(&hostname(), std::env::consts::OS)?;
        db.audit("vault_created", None)?;
        Ok(Self {
            db,
            mk,
            header,
            providers: HashMap::new(),
            stop: Arc::new(AtomicBool::new(false)),
            work_dir: work_dir(db_path),
            _lock: lock,
        })
    }

    /// Create a local database for a vault that already exists on a storage
    /// target (e.g. a second device joining the same vault). The password must
    /// unlock the target's vault key header.
    pub fn join(
        db_path: &Path,
        header_json: &[u8],
        password: &[u8],
        allow_weak_kdf: bool,
    ) -> Result<Self> {
        let lock = lock_db(db_path)?;
        let db = Db::open(db_path)?;
        if db.vault()?.is_some() {
            return Err(Error::InvalidInput(
                "a vault already exists in this database".into(),
            ));
        }
        let header = VaultKeyHeader::from_json(header_json)?;
        let mk = header.unlock(password, allow_weak_kdf)?;
        let json = String::from_utf8(header.to_json()?).expect("json is utf-8");
        db.insert_vault(&header.vault_id, header.protocol_version, &json)?;
        db.insert_master_key(
            header.key_version,
            &header.kdf,
            &serde_json::to_string(&header.kdf_params).unwrap(),
            &base64_decode(&header.salt)?,
            &base64_decode(&header.wrapped_master_key)?,
        )?;
        db.ensure_this_device(&hostname(), std::env::consts::OS)?;
        db.audit("vault_joined", None)?;
        Ok(Self {
            db,
            mk,
            header,
            providers: HashMap::new(),
            stop: Arc::new(AtomicBool::new(false)),
            work_dir: work_dir(db_path),
            _lock: lock,
        })
    }

    /// Shared flag that makes running jobs stop cleanly at the next chunk.
    pub fn set_stop_flag(&mut self, flag: Arc<AtomicBool>) {
        self.stop = flag;
    }

    pub(crate) fn stop_requested(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }

    /// Point a local/external target at a new path (mobile sandboxes and
    /// removable drives can change their mount path between launches).
    pub fn set_target_path(&mut self, id: &TargetId, path: &Path) -> Result<()> {
        let t = self.db.target(id)?;
        if !matches!(t.kind.as_str(), "local" | "external_hdd") {
            return Err(Error::InvalidInput("only local targets have a path".into()));
        }
        let cfg = serde_json::to_string(&LocalTargetConfig {
            path: path.to_path_buf(),
        })
        .unwrap();
        self.db.set_target_config(id, &cfg)?;
        self.providers.remove(id);
        Ok(())
    }

    /// Open an existing vault and unlock the master key with the password.
    /// Performs crash recovery of interrupted jobs.
    pub fn unlock(db_path: &Path, password: &[u8], allow_weak_kdf: bool) -> Result<Self> {
        if !db_path.exists() {
            return Err(Error::NotFound(format!(
                "no database at {}",
                db_path.display()
            )));
        }
        let lock = lock_db(db_path)?;
        let mut db = Db::open(db_path)?;
        let (_, json) = db
            .vault()?
            .ok_or_else(|| Error::NotFound("database has no vault; run init".into()))?;
        let header = VaultKeyHeader::from_json(json.as_bytes())?;
        let mk = header.unlock(password, allow_weak_kdf)?;
        let recovered = db.recover_interrupted_jobs()?;
        if recovered > 0 {
            db.audit(
                "jobs_recovered_after_interruption",
                Some(&format!("{{\"count\":{recovered}}}")),
            )?;
        }
        Ok(Self {
            db,
            mk,
            header,
            providers: HashMap::new(),
            stop: Arc::new(AtomicBool::new(false)),
            work_dir: work_dir(db_path),
            _lock: lock,
        })
    }

    pub fn vault_id(&self) -> VaultId {
        self.header.vault_id
    }

    pub fn db(&self) -> &Db {
        &self.db
    }

    pub fn db_mut(&mut self) -> &mut Db {
        &mut self.db
    }

    /// Register a local folder or external-drive folder as a backup target.
    /// Writes the target marker and the vault key header (wrapped master key)
    /// so the target is independently recoverable.
    pub fn add_local_target(
        &mut self,
        name: &str,
        path: &Path,
        kind: &str,
        chunk_size: u64,
    ) -> Result<TargetId> {
        if !matches!(kind, "local" | "external_hdd") {
            return Err(Error::InvalidInput(format!(
                "unsupported target type {kind} in Phase 1"
            )));
        }
        tv_chunker::ChunkPlan::new(0, chunk_size)?; // validates bounds
        let id = TargetId::new();
        let p = LocalFsProvider::new(path, chunk_size);
        p.initialize(&id, &self.header.vault_id)?;
        p.put_object(&tv_storage::ObjectKey::VaultHeader, &self.header.to_json()?)?;
        self.db.add_target(&TargetRow {
            id,
            kind: kind.into(),
            name: name.into(),
            config_json: serde_json::to_string(&LocalTargetConfig {
                path: path.to_path_buf(),
            })
            .unwrap(),
            chunk_size,
            max_object_size: None,
            enabled: true,
            required: true,
        })?;
        self.db.audit(
            "target_added",
            Some(&format!("{{\"target\":\"{id}\",\"type\":\"{kind}\"}}")),
        )?;
        Ok(id)
    }

    /// Register a Telegram private channel as a backup target (Phase 3).
    #[cfg(feature = "telegram")]
    pub fn add_telegram_target(
        &mut self,
        name: &str,
        chat_id: i64,
        chunk_size: u64,
    ) -> Result<TargetId> {
        tv_chunker::ChunkPlan::new(0, chunk_size)?;
        let id = TargetId::new();
        let p = tv_telegram::TelegramProvider::new(
            tv_telegram::TdClient::existing(),
            chat_id,
            self.header.vault_id,
            self.work_dir.join("telegram-upload"),
            chunk_size,
        );
        p.initialize(&id, &self.header.vault_id)?;
        if p.locate(&tv_storage::ObjectKey::VaultHeader)?.is_none() {
            p.put_object(&tv_storage::ObjectKey::VaultHeader, &self.header.to_json()?)?;
        }
        self.db.add_target(&TargetRow {
            id,
            kind: "telegram".into(),
            name: name.into(),
            config_json: serde_json::to_string(&TelegramTargetConfig { chat_id }).unwrap(),
            chunk_size,
            max_object_size: Some(tv_telegram::MAX_OBJECT_SIZE),
            enabled: true,
            required: true,
        })?;
        self.db.audit(
            "target_added",
            Some(&format!("{{\"target\":\"{id}\",\"type\":\"telegram\"}}")),
        )?;
        Ok(id)
    }

    /// Bring backups made by OTHER devices of this vault into the local
    /// catalog, by reading the encrypted manifests at a destination. Needed so
    /// a new or second device can browse and restore everything.
    pub fn import_catalog(&mut self, target: &TargetId) -> Result<ImportReport> {
        let p = self.provider(target)?;
        let mut rep = ImportReport::default();
        for loc in p.list_manifests()? {
            let obj = match p.get_object(&loc) {
                Ok(o) => o,
                Err(e) => {
                    rep.failed += 1;
                    rep.last_error = Some(e.code().as_str().into());
                    continue;
                }
            };
            let opened = match tv_manifest::open_manifest(&obj, &self.mk) {
                Ok(o) => o,
                Err(e) => {
                    rep.failed += 1;
                    rep.last_error = Some(e.code().as_str().into());
                    continue;
                }
            };
            let m = opened.manifest;
            if self.db.version_exists(&m.version_id)? {
                rep.already_known += 1;
                continue;
            }
            let chunks = m
                .chunks
                .iter()
                .map(|c| {
                    Ok(tv_queue::ImportedChunk {
                        index: c.index,
                        offset: c.offset,
                        len: c.len,
                        plaintext_hash: c.plaintext_sha256.clone(),
                        ciphertext_hash: c.ciphertext_sha256.clone(),
                        ciphertext_size: c.ciphertext_size,
                        nonce: hex::decode(&c.nonce)
                            .map_err(|_| Error::Corrupt("manifest nonce".into()))?,
                    })
                })
                .collect::<Result<Vec<_>>>()?;
            self.db.import_version(&tv_queue::ImportedVersion {
                asset_id: m.asset_id,
                version_id: m.version_id,
                version_number: m.version_number,
                name: m.original_name.clone(),
                media_type: m.media_type.clone(),
                mime_type: m.mime_type.clone(),
                sha256: m.sha256.clone(),
                file_size: m.file_size,
                source_mtime_ns: m.source_mtime_unix_ns,
                chunk_size: m.chunk_size,
                key_version: m.key_version,
                wrapped_dek: opened.wrapped_dek.0.to_vec(),
                created_at: m.created_at.clone(),
                chunks,
                manifest_format: m.manifest_format,
                manifest_payload: obj.clone(),
                manifest_hash: tv_core::hex32(&tv_hasher::sha256(&obj)),
                manifest_locator: loc.0.clone(),
                target_id: *target,
            })?;
            rep.imported += 1;
        }
        Ok(rep)
    }

    /// Reachability of every destination (for dashboards).
    pub fn targets_health(&mut self) -> Result<Vec<(TargetRow, tv_storage::StorageHealth)>> {
        let mut out = Vec::new();
        for t in self.db.targets(false)? {
            let h = match self.provider(&t.id).and_then(|p| p.health_check()) {
                Ok(h) => h,
                Err(e) => tv_storage::StorageHealth {
                    available: false,
                    free_bytes: None,
                    message: e.to_string(),
                },
            };
            self.db
                .set_target_health(&t.id, if h.available { "ok" } else { "unavailable" })?;
            out.push((t, h));
        }
        Ok(out)
    }

    /// Replace the provider for a target (tests use this to inject faults;
    /// Phase 3 uses it to attach the Telegram adapter).
    pub fn attach_provider(&mut self, id: TargetId, p: Arc<dyn StorageProvider>) {
        self.providers.insert(id, p);
    }

    pub(crate) fn provider(&mut self, id: &TargetId) -> Result<Arc<dyn StorageProvider>> {
        if let Some(p) = self.providers.get(id) {
            return Ok(p.clone());
        }
        let t = self.db.target(id)?;
        let p: Arc<dyn StorageProvider> = match t.kind.as_str() {
            "local" | "external_hdd" => {
                let c: LocalTargetConfig = serde_json::from_str(&t.config_json)
                    .map_err(|e| Error::Corrupt(format!("target config: {e}")))?;
                Arc::new(LocalFsProvider::new(c.path, t.chunk_size))
            }
            other => {
                return Err(Error::InvalidInput(format!(
                    "no adapter for target type {other} in this build"
                )))
            }
        };
        self.providers.insert(*id, p.clone());
        Ok(p)
    }

    // ------------- job control (also available without unlocking: see `control`) -------------

    pub fn pause_job(&mut self, id: &JobId) -> Result<()> {
        control::pause(&mut self.db, id)
    }
    pub fn resume_job(&mut self, id: &JobId) -> Result<()> {
        control::resume(&mut self.db, id)
    }
    pub fn cancel_job(&mut self, id: &JobId) -> Result<()> {
        control::cancel(&mut self.db, id)
    }
}

/// Job control that needs only the database (no password), so a UI process
/// can pause/resume/cancel while the engine runs.
pub mod control {
    use super::*;

    pub fn pause(db: &mut Db, id: &JobId) -> Result<()> {
        db.transition_backup_job(id, JobStatus::Paused, Some("paused by user"))
            .map(|_| ())
    }
    pub fn resume(db: &mut Db, id: &JobId) -> Result<()> {
        db.transition_backup_job(id, JobStatus::Pending, Some("resumed by user"))
            .map(|_| ())
    }
    pub fn cancel(db: &mut Db, id: &JobId) -> Result<()> {
        db.transition_backup_job(id, JobStatus::Cancelled, Some("cancelled by user"))
            .map(|_| ())
    }
    /// Retry a failed job now (also clears the permanent-error block).
    pub fn retry(db: &mut Db, id: &JobId) -> Result<()> {
        db.transition_backup_job(id, JobStatus::Pending, Some("retry requested by user"))
            .map(|_| ())
    }
}

fn base64_decode(s: &str) -> Result<Vec<u8>> {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD
        .decode(s)
        .map_err(|_| Error::Corrupt("bad base64 in vault header".into()))
}

fn hostname() -> String {
    std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .unwrap_or_else(|_| "this-device".into())
}

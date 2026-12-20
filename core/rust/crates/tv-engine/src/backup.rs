//! Durable backup pipeline (docs/BACKUP_PROTOCOL.md).
//!
//! Per job (one file version -> one target):
//!   Pending -> Uploading: for each chunk without a verified copy:
//!       read -> SHA-256 -> encrypt -> put -> re-read & verify -> COMMIT
//!   Uploading -> Verifying: download + decrypt + hash-chain every chunk
//!   Verifying -> Completed: manifest uploaded + verified, in one transaction
//!
//! Every chunk commit is a separate SQLite transaction written only after the
//! destination confirmed the bytes, so a crash at any point loses at most the
//! chunk in flight. Verified chunks are never uploaded again.

use std::sync::Arc;
use std::time::UNIX_EPOCH;

use tv_chunker::{seal_chunk, ChunkBinding, ChunkPlan, ChunkReader};
use tv_core::protocol::{CHUNK_OVERHEAD, PROTOCOL_VERSION};
use tv_core::{ChunkId, Error, JobId, Result, StorageErrorKind as K, TargetId};
use tv_crypto::keyring::unwrap_dek;
use tv_crypto::{random_nonce, SecretKey, WrappedKey};
use tv_manifest::{seal_manifest, ChunkEntry, Manifest, MANIFEST_FORMAT};
use tv_queue::{AssetRow, ChunkRow, JobStatus, VersionRow};
use tv_storage::{ObjectKey, RemoteLocator, StorageProvider, VerificationResult};

use crate::Vault;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JobOutcome {
    Completed,
    WaitingForStorage(String),
    Paused,
    Failed(String),
    Skipped,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct PathStatus {
    pub path: String,
    pub version_id: Option<String>,
    /// true only when every enabled+required destination is verified
    pub backed_up: bool,
    pub error_code: Option<String>,
}

#[derive(Debug, Default, Clone, serde::Serialize)]
pub struct RunReport {
    pub completed: u64,
    pub waiting: u64,
    pub failed: u64,
    pub paused: u64,
    pub chunks_uploaded: u64,
}

impl Vault {
    /// Run every runnable job once, in creation order.
    pub fn run_pending(&mut self) -> Result<RunReport> {
        let mut rep = RunReport::default();
        for job in self.db.runnable_backup_jobs()? {
            if self.stop_requested() {
                break;
            }
            let before = self.db.backup_job(&job.id)?.chunks_done;
            let out = self.run_job(&job.id)?;
            let after = self.db.backup_job(&job.id)?.chunks_done;
            rep.chunks_uploaded += after.saturating_sub(before);
            match out {
                JobOutcome::Completed => rep.completed += 1,
                JobOutcome::WaitingForStorage(_) => rep.waiting += 1,
                JobOutcome::Failed(_) => rep.failed += 1,
                JobOutcome::Paused => rep.paused += 1,
                JobOutcome::Skipped => {}
            }
        }
        Ok(rep)
    }

    /// Back up specific files that live under `root` (mobile: originals
    /// exported from the photo library into a staging folder). Scans `root`,
    /// re-arms any stopped/failed job of these files, runs only their jobs,
    /// and reports per-file whether every required destination is verified.
    pub fn backup_paths(
        &mut self,
        root: &std::path::Path,
        paths: &[std::path::PathBuf],
    ) -> Result<Vec<PathStatus>> {
        self.scan(root)?;
        let mut out = Vec::with_capacity(paths.len());
        for p in paths {
            out.push(self.backup_one_path(p)?);
        }
        Ok(out)
    }

    fn backup_one_path(&mut self, p: &std::path::Path) -> Result<PathStatus> {
        let abs = std::fs::canonicalize(p)?.to_string_lossy().to_string();
        let Some(asset) = self.db.asset_by_source_path(&abs)? else {
            return Ok(PathStatus {
                path: abs,
                version_id: None,
                backed_up: false,
                error_code: Some("NOT_SCANNED".into()),
            });
        };
        let Some(v) = self.db.latest_version(&asset)? else {
            return Ok(PathStatus {
                path: abs,
                version_id: None,
                backed_up: false,
                error_code: Some("NOT_SCANNED".into()),
            });
        };
        let content = v.dedup_of.unwrap_or(v.id);
        let mut last_error = None;
        for job in self.db.backup_jobs_for_version(&content)? {
            if self.stop_requested() {
                break;
            }
            if matches!(
                job.status,
                JobStatus::Failed | JobStatus::Cancelled | JobStatus::Paused
            ) {
                self.db.transition_backup_job(
                    &job.id,
                    JobStatus::Pending,
                    Some("re-armed for a new backup attempt"),
                )?;
            }
            match self.run_job(&job.id)? {
                JobOutcome::Completed | JobOutcome::Skipped | JobOutcome::Paused => {}
                JobOutcome::WaitingForStorage(_) | JobOutcome::Failed(_) => {
                    last_error = self.db.backup_job(&job.id)?.error_code;
                }
            }
        }
        let (req, done) = self.db.version_backup_status(&v.id)?;
        Ok(PathStatus {
            path: abs,
            version_id: Some(v.id.to_string()),
            backed_up: req > 0 && done >= req,
            error_code: last_error,
        })
    }

    /// Run one job to completion or to its next durable stopping point.
    /// Errors that belong to the job are recorded on the job and returned as
    /// an outcome; only database/internal errors are returned as `Err`.
    pub fn run_job(&mut self, id: &JobId) -> Result<JobOutcome> {
        let job = self.db.backup_job(id)?;
        let provider = self.provider(&job.target_id)?;

        // Health check first: never start writing to an absent destination.
        let health = provider.health_check()?;
        self.db.set_target_health(
            &job.target_id,
            if health.available {
                "ok"
            } else {
                "unavailable"
            },
        )?;
        match job.status {
            JobStatus::Pending => {}
            JobStatus::WaitingForStorage | JobStatus::WaitingForNetwork | JobStatus::Failed => {
                if !health.available {
                    return Ok(JobOutcome::WaitingForStorage(health.message));
                }
                self.db.transition_backup_job(
                    id,
                    JobStatus::Pending,
                    Some("destination available again"),
                )?;
            }
            _ => return Ok(JobOutcome::Skipped),
        }
        if !health.available {
            let e = Error::storage(K::Unavailable, health.message.clone());
            self.db
                .fail_backup_job(id, JobStatus::WaitingForStorage, &e)?;
            return Ok(JobOutcome::WaitingForStorage(health.message));
        }

        self.db
            .transition_backup_job(id, JobStatus::Uploading, None)?;
        match self.process(id, &job.target_id, provider) {
            Ok(()) => Ok(JobOutcome::Completed),
            Err(e) => self.handle_job_error(id, e),
        }
    }

    fn handle_job_error(&mut self, id: &JobId, e: Error) -> Result<JobOutcome> {
        let current = self.db.backup_job(id)?.status;
        if matches!(e, Error::Interrupted(_))
            || matches!(current, JobStatus::Paused | JobStatus::Cancelled)
        {
            return Ok(JobOutcome::Paused);
        }
        if matches!(e, Error::Db(_)) {
            return Err(e); // the database itself is the problem; don't try to record it there
        }
        let to = match e.code() {
            tv_core::ErrorCode::StorageUnavailable
            | tv_core::ErrorCode::StorageFull
            | tv_core::ErrorCode::StorageRateLimited => JobStatus::WaitingForStorage,
            _ => JobStatus::Failed,
        };
        self.db.fail_backup_job(id, to, &e)?;
        Ok(match to {
            JobStatus::WaitingForStorage => JobOutcome::WaitingForStorage(e.to_string()),
            _ => JobOutcome::Failed(format!("{}: {e}", e.code().as_str())),
        })
    }

    fn process(
        &mut self,
        id: &JobId,
        target: &TargetId,
        provider: Arc<dyn StorageProvider>,
    ) -> Result<()> {
        let job = self.db.backup_job(id)?;
        let version = self.db.version(&job.version_id)?;
        let asset = self.db.asset(&version.asset_id)?;
        let wrapped = WrappedKey::from_slice(
            version
                .wrapped_dek
                .as_deref()
                .ok_or_else(|| Error::Corrupt("job points at a dedup version".into()))?,
        )?;
        let dek = unwrap_dek(&self.mk, &wrapped, &version.id, version.key_version)?;

        // Up to 3 rounds: a verification round that finds a bad copy marks it
        // and the next round re-uploads only that chunk.
        for round in 0..3 {
            self.upload_missing_chunks(id, target, &provider, &version, &asset, &dek)?;
            self.db
                .transition_backup_job(id, JobStatus::Verifying, None)?;
            let manifest = self.build_manifest(&version, &asset)?;
            let failures = {
                let chunks = self.db.chunks_for_version(&version.id)?;
                let mut locs = Vec::with_capacity(chunks.len());
                for c in &chunks {
                    let l = self
                        .db
                        .copy_locator(&c.id, target)?
                        .map(|(l, _)| l)
                        .unwrap_or_default();
                    locs.push(RemoteLocator(l));
                }
                let locate = |i: u64| Ok(locs[i as usize].clone());
                tv_restore::verify_version_end_to_end(provider.as_ref(), &manifest, &dek, &locate)?
            };
            if failures.is_empty() {
                self.store_manifest(id, target, &provider, &manifest, &dek, &wrapped)?;
                return Ok(());
            }
            for (idx, err) in &failures {
                let c = self.db.chunk(&version.id, *idx)?.expect("chunk row exists");
                self.db
                    .mark_copy(&c.id, target, "corrupt", Some(err.code().as_str()))?;
            }
            self.db.audit(
                "verification_found_bad_chunks",
                Some(&format!(
                    "{{\"count\":{},\"round\":{round}}}",
                    failures.len()
                )),
            )?;
            self.db.transition_backup_job(
                id,
                JobStatus::Uploading,
                Some("re-uploading chunks that failed verification"),
            )?;
        }
        Err(Error::Integrity(
            "destination keeps returning corrupted data".into(),
        ))
    }

    fn check_not_paused(&self, id: &JobId) -> Result<()> {
        if self.stop_requested() {
            return Err(Error::Interrupted("stop requested".into()));
        }
        match self.db.backup_job(id)?.status {
            JobStatus::Uploading | JobStatus::Verifying => Ok(()),
            s => Err(Error::Interrupted(format!("job is now {s}"))),
        }
    }

    fn upload_missing_chunks(
        &mut self,
        id: &JobId,
        target: &TargetId,
        provider: &Arc<dyn StorageProvider>,
        version: &VersionRow,
        asset: &AssetRow,
        dek: &SecretKey,
    ) -> Result<()> {
        let done = self.db.verified_chunk_indices(&version.id, target)?;
        if done.len() as u64 == version.chunk_count {
            return Ok(());
        }
        let path = asset
            .source_path
            .as_deref()
            .ok_or_else(|| Error::NotFound("asset has no source path".into()))?;
        let meta = std::fs::metadata(path).map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                Error::SourceChanged("source file no longer exists".into())
            } else {
                e.into()
            }
        })?;
        let mt = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_nanos() as i64);
        if meta.len() != version.file_size
            || (version.source_mtime_ns.is_some() && mt != version.source_mtime_ns)
        {
            return Err(Error::SourceChanged(
                "size or modification time differs from the scanned version".into(),
            ));
        }
        let plan = ChunkPlan::new(version.file_size, version.chunk_size)?;
        let mut reader = ChunkReader::open(std::path::Path::new(path), plan)?;

        for index in 0..plan.chunk_count() {
            if done.contains(&index) {
                continue;
            }
            self.check_not_paused(id)?;
            let len = plan.len(index)?;
            let binding = ChunkBinding {
                asset_id: asset.id,
                version_id: version.id,
                chunk_index: index,
                plaintext_len: len,
                key_version: version.key_version,
            };
            let plaintext = reader.read_chunk(index)?;
            let existing = self.db.chunk(&version.id, index)?;
            let (sealed, row, is_new) = match existing {
                Some(row) => {
                    // Chunk already stored on another target (or a copy went bad):
                    // re-create the identical object with the stored nonce, but
                    // ONLY if the plaintext is byte-identical (hash check). This
                    // never encrypts different data under the same nonce.
                    if tv_core::hex32(&tv_hasher::sha256(plaintext)) != row.plaintext_hash {
                        return Err(Error::SourceChanged(format!(
                            "chunk {index} content changed since first upload"
                        )));
                    }
                    let nonce: [u8; 12] = row
                        .nonce
                        .as_slice()
                        .try_into()
                        .map_err(|_| Error::Corrupt("nonce".into()))?;
                    let s = seal_chunk(dek, &binding, nonce, plaintext)?;
                    if tv_core::hex32(&s.ciphertext_sha256) != row.ciphertext_hash {
                        return Err(Error::Integrity(format!(
                            "chunk {index} re-encryption mismatch"
                        )));
                    }
                    (s, row, false)
                }
                None => {
                    let s = seal_chunk(dek, &binding, random_nonce()?, plaintext)?;
                    let row = ChunkRow {
                        id: ChunkId::new(),
                        version_id: version.id,
                        index,
                        offset: plan.offset(index),
                        len,
                        plaintext_hash: tv_core::hex32(&s.plaintext_sha256),
                        ciphertext_hash: tv_core::hex32(&s.ciphertext_sha256),
                        ciphertext_size: s.object.len() as u64,
                        nonce: s.nonce.to_vec(),
                        auth_tag: s.tag.to_vec(),
                        key_version: version.key_version,
                    };
                    (s, row, true)
                }
            };
            tv_core::fault::checkpoint("before_chunk_put");
            let obj = provider.put_object(
                &ObjectKey::Chunk {
                    version_id: version.id,
                    index,
                },
                &sealed.object,
            )?;
            match provider.verify(
                &obj.locator,
                &sealed.ciphertext_sha256,
                sealed.object.len() as u64,
            )? {
                VerificationResult::Ok => {}
                other => {
                    return Err(Error::storage(
                        K::Corrupt,
                        format!("chunk {index} failed read-back verification: {other:?}"),
                    ))
                }
            }
            tv_core::fault::checkpoint("chunk_put_before_commit");
            self.db
                .commit_verified_chunk(&row, is_new, target, &obj.locator.0, id)?;
            tv_core::fault::checkpoint("chunk_committed");
        }
        Ok(())
    }

    pub(crate) fn build_manifest(
        &self,
        version: &VersionRow,
        asset: &AssetRow,
    ) -> Result<Manifest> {
        let rows = self.db.chunks_for_version(&version.id)?;
        if rows.len() as u64 != version.chunk_count {
            return Err(Error::Integrity(format!(
                "{} of {} chunk records present",
                rows.len(),
                version.chunk_count
            )));
        }
        Ok(Manifest {
            manifest_format: MANIFEST_FORMAT,
            protocol_version: PROTOCOL_VERSION,
            vault_id: self.header.vault_id,
            asset_id: asset.id,
            version_id: version.id,
            version_number: version.version_number,
            original_name: asset.original_name.clone(),
            media_type: asset.media_type.clone(),
            mime_type: asset.mime_type.clone(),
            file_size: version.file_size,
            sha256: version.sha256.clone(),
            source_mtime_unix_ns: version.source_mtime_ns,
            chunk_size: version.chunk_size,
            key_version: version.key_version,
            created_at: version.created_at.clone(),
            chunks: rows
                .iter()
                .map(|c| ChunkEntry {
                    index: c.index,
                    offset: c.offset,
                    len: c.len,
                    plaintext_sha256: c.plaintext_hash.clone(),
                    ciphertext_sha256: c.ciphertext_hash.clone(),
                    ciphertext_size: c.len + CHUNK_OVERHEAD,
                    nonce: hex::encode(&c.nonce),
                })
                .collect(),
        })
    }

    fn store_manifest(
        &mut self,
        id: &JobId,
        target: &TargetId,
        provider: &Arc<dyn StorageProvider>,
        manifest: &Manifest,
        dek: &SecretKey,
        wrapped: &WrappedKey,
    ) -> Result<()> {
        let (mid, payload, hash) = match self.db.manifest_for_version(&manifest.version_id)? {
            Some(m) => m,
            None => {
                let s = seal_manifest(manifest, dek, wrapped)?;
                let h = tv_core::hex32(&s.ciphertext_sha256);
                let mid = self.db.insert_manifest(
                    &manifest.version_id,
                    MANIFEST_FORMAT,
                    manifest.key_version,
                    &s.object,
                    &h,
                )?;
                (mid, s.object, h)
            }
        };
        let obj = provider.put_object(
            &ObjectKey::Manifest {
                version_id: manifest.version_id,
            },
            &payload,
        )?;
        let expected = tv_core::parse_hex32(&hash)?;
        if provider.verify(&obj.locator, &expected, payload.len() as u64)? != VerificationResult::Ok
        {
            return Err(Error::storage(
                K::Corrupt,
                "manifest failed read-back verification",
            ));
        }
        // Prove the stored manifest really opens with the master key.
        tv_manifest::open_manifest(&provider.get_object(&obj.locator)?, &self.mk)?;
        tv_core::fault::checkpoint("manifest_stored_before_complete");
        self.db
            .complete_backup_job(id, &mid, target, &obj.locator.0)
    }
}

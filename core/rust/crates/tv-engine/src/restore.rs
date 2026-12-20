//! Restore orchestration with durable progress (restore_jobs/restore_chunks).

use std::path::Path;
use std::sync::Arc;

use tv_core::{Error, JobId, Result, TargetId, VersionId};
use tv_queue::RestoreStatus;
use tv_restore::{restore_version, DbProgress, RestoreRequest, RestoredFile};
use tv_storage::{ObjectKey, RemoteLocator, StorageProvider};

use crate::Vault;

/// Order in which sources are tried: local copies first (fast, free), then
/// removable drives, then network destinations.
fn source_priority(kind: &str) -> u8 {
    match kind {
        "local" => 0,
        "external_hdd" => 1,
        "nas_smb" => 2,
        "telegram" => 3,
        _ => 9,
    }
}

impl Vault {
    /// Create a restore job for `version` into `dest_dir` and run it.
    pub fn restore(
        &mut self,
        version: &VersionId,
        dest_dir: &Path,
    ) -> Result<(JobId, Result<RestoredFile>)> {
        let v = self.db.version(version)?;
        let content = v.dedup_of.unwrap_or(v.id);
        let cv = self.db.version(&content)?;
        std::fs::create_dir_all(dest_dir)?;
        let dest = std::fs::canonicalize(dest_dir)?;
        let job = JobId::new();
        let temp = dest.join(format!(".televault-restore-{job}.part"));
        let id = self.db.create_restore_job(
            version,
            None,
            &dest.to_string_lossy(),
            &temp.to_string_lossy(),
            cv.chunk_count,
        )?;
        let r = self.run_restore_job(&id);
        Ok((id, r))
    }

    /// Run (or resume) a restore job. Picks the best healthy source that has a
    /// verified manifest for the content.
    pub fn run_restore_job(&mut self, id: &JobId) -> Result<RestoredFile> {
        let job = self.db.restore_job(id)?;
        match job.status {
            RestoreStatus::Pending => {}
            RestoreStatus::Paused | RestoreStatus::Failed => {
                self.db
                    .transition_restore_job(id, RestoreStatus::Pending, Some("resumed"))?
            }
            s => {
                return Err(Error::InvalidInput(format!(
                    "restore job is {}",
                    s.as_str()
                )))
            }
        }
        let v = self.db.version(&job.version_id)?;
        let content = v.dedup_of.unwrap_or(v.id);
        let display_name = self.db.asset(&v.asset_id)?.original_name;

        let (target, provider, manifest_loc) = match self.pick_source(&content) {
            Ok(x) => x,
            Err(e) => {
                self.db.fail_restore_job(id, &e)?;
                return Err(e);
            }
        };
        self.db.transition_restore_job(
            id,
            RestoreStatus::Downloading,
            Some(&format!("source target {target}")),
        )?;
        let result = self.do_restore(
            id,
            &content,
            &display_name,
            provider,
            &manifest_loc,
            &job.destination,
            &job.temp_path,
            &target,
        );
        match &result {
            Ok(f) => self
                .db
                .complete_restore_job(id, &f.path.to_string_lossy())?,
            Err(Error::Interrupted(_)) => {
                self.db
                    .transition_restore_job(id, RestoreStatus::Paused, Some("interrupted"))?
            }
            Err(e) => {
                let cur = self.db.restore_job(id)?.status;
                if cur != RestoreStatus::Failed {
                    self.db.fail_restore_job(id, e)?;
                }
            }
        }
        result
    }

    fn pick_source(
        &mut self,
        content: &VersionId,
    ) -> Result<(TargetId, Arc<dyn StorageProvider>, RemoteLocator)> {
        let mut targets = self.db.targets(false)?;
        targets.sort_by_key(|t| source_priority(&t.kind));
        let mut last_err = None;
        for t in targets {
            let Some(loc) = self.db.manifest_locator(content, &t.id)? else {
                continue;
            };
            let p = self.provider(&t.id)?;
            match p.health_check() {
                Ok(h) if h.available => return Ok((t.id, p, RemoteLocator(loc))),
                Ok(h) => {
                    last_err = Some(Error::storage(
                        tv_core::StorageErrorKind::Unavailable,
                        h.message,
                    ))
                }
                Err(e) => last_err = Some(e),
            }
        }
        Err(last_err.unwrap_or_else(|| {
            Error::NotFound("no destination holds a verified copy of this file".into())
        }))
    }

    #[allow(clippy::too_many_arguments)]
    fn do_restore(
        &mut self,
        id: &JobId,
        content: &VersionId,
        display_name: &str,
        provider: Arc<dyn StorageProvider>,
        manifest_loc: &RemoteLocator,
        dest: &str,
        temp: &str,
        target: &TargetId,
    ) -> Result<RestoredFile> {
        let manifest_obj = provider.get_object(manifest_loc)?;
        // Chunk locators from the database; fall back to the adapter's own lookup.
        let chunks = self.db.chunks_for_version(content)?;
        let mut locs = Vec::with_capacity(chunks.len());
        for c in &chunks {
            let l = match self.db.copy_locator(&c.id, target)? {
                Some((l, _)) => RemoteLocator(l),
                None => provider
                    .locate(&ObjectKey::Chunk {
                        version_id: *content,
                        index: c.index,
                    })?
                    .ok_or_else(|| {
                        Error::storage(
                            tv_core::StorageErrorKind::NotFound,
                            format!("chunk {} missing", c.index),
                        )
                    })?,
            };
            locs.push(l);
        }
        let locate = move |i: u64| -> Result<RemoteLocator> {
            locs.get(i as usize)
                .cloned()
                .ok_or_else(|| Error::Corrupt(format!("no locator for chunk {i}")))
        };
        let never = || false;
        let req = RestoreRequest {
            storage: provider.as_ref(),
            manifest_object: &manifest_obj,
            master_key: &self.mk,
            dest_dir: Path::new(dest),
            temp_path: Path::new(temp),
            locate: &locate,
            should_stop: &never,
            file_name: Some(display_name),
        };
        let mut progress = DbProgress {
            db: &mut self.db,
            job: *id,
        };
        restore_version(&req, &mut progress)
    }
}

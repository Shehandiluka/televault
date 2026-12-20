//! Durable job queue. All state changes are transactional and audited in
//! `job_events`.

use rusqlite::{params, OptionalExtension, Row, Transaction};
use std::collections::HashSet;
use tv_core::time::{now_rfc3339, rfc3339_after_secs};
use tv_core::{Error, JobId, Result, TargetId, VersionId};

use crate::catalog::uuid_col;
use crate::state::{JobStatus, RestoreStatus};
use crate::{dberr, Db};

#[derive(Clone, Debug)]
pub struct BackupJobRow {
    pub id: JobId,
    pub version_id: VersionId,
    pub target_id: TargetId,
    pub status: JobStatus,
    pub attempts: u32,
    pub max_attempts: u32,
    pub next_retry_at: Option<String>,
    pub error_code: Option<String>,
    pub error_message: Option<String>,
    pub chunks_total: u64,
    pub chunks_done: u64,
    pub updated_at: String,
}

const JOB_COLS: &str = "id,version_id,target_id,status,attempts,max_attempts,next_retry_at,error_code,error_message,chunks_total,chunks_done,updated_at";
fn job_row(r: &Row) -> rusqlite::Result<BackupJobRow> {
    let st: String = r.get(3)?;
    Ok(BackupJobRow {
        id: uuid_col(r, 0, JobId::parse)?,
        version_id: uuid_col(r, 1, VersionId::parse)?,
        target_id: uuid_col(r, 2, TargetId::parse)?,
        status: st.parse().map_err(|e: Error| {
            rusqlite::Error::FromSqlConversionFailure(3, rusqlite::types::Type::Text, Box::new(e))
        })?,
        attempts: r.get(4)?,
        max_attempts: r.get(5)?,
        next_retry_at: r.get(6)?,
        error_code: r.get(7)?,
        error_message: r.get(8)?,
        chunks_total: r.get::<_, i64>(9)? as u64,
        chunks_done: r.get::<_, i64>(10)? as u64,
        updated_at: r.get(11)?,
    })
}

#[derive(Clone, Debug)]
pub struct RestoreJobRow {
    pub id: JobId,
    pub version_id: VersionId,
    pub source_target_id: Option<TargetId>,
    pub destination: String,
    pub temp_path: String,
    pub final_path: Option<String>,
    pub status: RestoreStatus,
    pub chunks_total: u64,
    pub chunks_done: u64,
    pub error_code: Option<String>,
    pub error_message: Option<String>,
}

const RJOB_COLS: &str = "id,version_id,source_target_id,destination,temp_path,final_path,status,chunks_total,chunks_done,error_code,error_message";
fn rjob_row(r: &Row) -> rusqlite::Result<RestoreJobRow> {
    let st: String = r.get(6)?;
    let src: Option<String> = r.get(2)?;
    Ok(RestoreJobRow {
        id: uuid_col(r, 0, JobId::parse)?,
        version_id: uuid_col(r, 1, VersionId::parse)?,
        source_target_id: src.and_then(|s| TargetId::parse(&s).ok()),
        destination: r.get(3)?,
        temp_path: r.get(4)?,
        final_path: r.get(5)?,
        status: st.parse().map_err(|e: Error| {
            rusqlite::Error::FromSqlConversionFailure(6, rusqlite::types::Type::Text, Box::new(e))
        })?,
        chunks_total: r.get::<_, i64>(7)? as u64,
        chunks_done: r.get::<_, i64>(8)? as u64,
        error_code: r.get(9)?,
        error_message: r.get(10)?,
    })
}

/// (from_status, to_status, reason)
pub type JobEvent = (Option<String>, String, Option<String>);

/// Exponential backoff: 30 s, 60 s, 120 s … capped at 6 h.
pub fn retry_backoff_secs(attempts: u32) -> i64 {
    let exp = attempts.saturating_sub(1).min(20);
    (30i64 << exp).min(6 * 3600)
}

fn event(
    tx: &Transaction,
    kind: &str,
    id: &JobId,
    from: Option<&str>,
    to: &str,
    reason: Option<&str>,
) -> Result<()> {
    tx.execute(
        "INSERT INTO job_events(job_kind,job_id,from_status,to_status,reason,created_at) VALUES (?1,?2,?3,?4,?5,?6)",
        params![kind, id.to_string(), from, to, reason, now_rfc3339()],
    )
    .map_err(dberr)?;
    Ok(())
}

fn tx_transition_backup(
    tx: &Transaction,
    id: &JobId,
    to: JobStatus,
    reason: Option<&str>,
) -> Result<JobStatus> {
    let cur: String = tx
        .query_row(
            "SELECT status FROM backup_jobs WHERE id=?1",
            [id.to_string()],
            |r| r.get(0),
        )
        .optional()
        .map_err(dberr)?
        .ok_or_else(|| Error::NotFound(format!("backup job {id}")))?;
    let from: JobStatus = cur.parse()?;
    if !from.can_transition_to(to) {
        return Err(Error::InvalidTransition {
            from: from.to_string(),
            to: to.to_string(),
        });
    }
    let now = now_rfc3339();
    tx.execute(
        "UPDATE backup_jobs SET status=?2, updated_at=?3, completed_at=CASE WHEN ?2='Completed' THEN ?3 ELSE completed_at END WHERE id=?1",
        params![id.to_string(), to.as_str(), now],
    )
    .map_err(dberr)?;
    event(tx, "backup", id, Some(from.as_str()), to.as_str(), reason)?;
    Ok(from)
}

impl Db {
    // ---------------- backup jobs ----------------

    /// Create a job (idempotent per version+target). Returns the job id.
    pub fn create_backup_job(
        &mut self,
        version: &VersionId,
        target: &TargetId,
        chunks_total: u64,
    ) -> Result<JobId> {
        let tx = self.conn.transaction().map_err(dberr)?;
        if let Some(id) = tx
            .query_row(
                "SELECT id FROM backup_jobs WHERE version_id=?1 AND target_id=?2",
                params![version.to_string(), target.to_string()],
                |r| r.get::<_, String>(0),
            )
            .optional()
            .map_err(dberr)?
        {
            return JobId::parse(&id);
        }
        let id = JobId::new();
        let now = now_rfc3339();
        tx.execute(
            "INSERT INTO backup_jobs(id,version_id,target_id,status,chunks_total,created_at,updated_at) VALUES (?1,?2,?3,'Pending',?4,?5,?5)",
            params![id.to_string(), version.to_string(), target.to_string(), chunks_total as i64, now],
        )
        .map_err(dberr)?;
        event(&tx, "backup", &id, None, "Pending", Some("created"))?;
        tx.commit().map_err(dberr)?;
        Ok(id)
    }

    pub fn backup_job(&self, id: &JobId) -> Result<BackupJobRow> {
        self.conn
            .query_row(
                &format!("SELECT {JOB_COLS} FROM backup_jobs WHERE id=?1"),
                [id.to_string()],
                job_row,
            )
            .optional()
            .map_err(dberr)?
            .ok_or_else(|| Error::NotFound(format!("backup job {id}")))
    }

    pub fn backup_jobs(&self) -> Result<Vec<BackupJobRow>> {
        let mut st = self
            .conn
            .prepare(&format!(
                "SELECT {JOB_COLS} FROM backup_jobs ORDER BY created_at"
            ))
            .map_err(dberr)?;
        let rows = st.query_map([], job_row).map_err(dberr)?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(dberr)
    }

    pub fn backup_jobs_for_version(&self, v: &VersionId) -> Result<Vec<BackupJobRow>> {
        let mut st = self
            .conn
            .prepare(&format!(
                "SELECT {JOB_COLS} FROM backup_jobs WHERE version_id=?1"
            ))
            .map_err(dberr)?;
        let rows = st.query_map([v.to_string()], job_row).map_err(dberr)?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(dberr)
    }

    /// Validated, transactional, audited state change.
    pub fn transition_backup_job(
        &mut self,
        id: &JobId,
        to: JobStatus,
        reason: Option<&str>,
    ) -> Result<JobStatus> {
        let tx = self.conn.transaction().map_err(dberr)?;
        let from = tx_transition_backup(&tx, id, to, reason)?;
        if to == JobStatus::Pending {
            tx.execute(
                "UPDATE backup_jobs SET next_retry_at=NULL WHERE id=?1",
                [id.to_string()],
            )
            .map_err(dberr)?;
        }
        tx.commit().map_err(dberr)?;
        Ok(from)
    }

    /// Record a failure: attempts+1, error stored, retry scheduled.
    pub fn fail_backup_job(&mut self, id: &JobId, to: JobStatus, err: &Error) -> Result<()> {
        let tx = self.conn.transaction().map_err(dberr)?;
        let attempts: u32 = tx
            .query_row(
                "SELECT attempts FROM backup_jobs WHERE id=?1",
                [id.to_string()],
                |r| r.get(0),
            )
            .map_err(dberr)?;
        let attempts = attempts + 1;
        let msg = err.to_string();
        tx_transition_backup(
            &tx,
            id,
            to,
            Some(&format!("{}: {}", err.code().as_str(), msg)),
        )?;
        tx.execute(
            "UPDATE backup_jobs SET attempts=?2, error_code=?3, error_message=?4, next_retry_at=?5 WHERE id=?1",
            params![
                id.to_string(), attempts, err.code().as_str(), msg,
                rfc3339_after_secs(retry_backoff_secs(attempts))
            ],
        )
        .map_err(dberr)?;
        tx.commit().map_err(dberr)
    }

    /// Jobs a worker may pick up now: Pending; Failed whose retry time has
    /// come and that have attempts left (transient errors only); and jobs
    /// waiting for storage/network (the engine re-checks health first).
    pub fn runnable_backup_jobs(&self) -> Result<Vec<BackupJobRow>> {
        let now = now_rfc3339();
        let mut st = self
            .conn
            .prepare(&format!(
                "SELECT {JOB_COLS} FROM backup_jobs WHERE status='Pending'
                   OR status IN ('WaitingForStorage','WaitingForNetwork')
                   OR (status='Failed' AND attempts < max_attempts AND next_retry_at <= ?1
                       AND error_code NOT IN ('SOURCE_CHANGED','INTEGRITY_FAILED','AUTH_FAILED','WRONG_PASSWORD','INVALID_INPUT'))
                 ORDER BY created_at"
            ))
            .map_err(dberr)?;
        let rows = st.query_map([now], job_row).map_err(dberr)?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(dberr)
    }

    /// Startup crash recovery: jobs left in an active state by a dead process
    /// go back to Pending. Safe because all progress is per-chunk and durable.
    pub fn recover_interrupted_jobs(&mut self) -> Result<u64> {
        let tx = self.conn.transaction().map_err(dberr)?;
        let ids: Vec<String> = {
            let mut st = tx
                .prepare("SELECT id FROM backup_jobs WHERE status IN ('Scanning','Hashing','Encrypting','Chunking','Uploading','Verifying')")
                .map_err(dberr)?;
            let rows = st.query_map([], |r| r.get(0)).map_err(dberr)?;
            rows.collect::<rusqlite::Result<_>>().map_err(dberr)?
        };
        for id in &ids {
            tx_transition_backup(
                &tx,
                &JobId::parse(id)?,
                JobStatus::Pending,
                Some("recovered after interruption"),
            )?;
        }
        let r_ids: Vec<String> = {
            let mut st = tx
                .prepare("SELECT id FROM restore_jobs WHERE status IN ('Downloading','Verifying')")
                .map_err(dberr)?;
            let rows = st.query_map([], |r| r.get(0)).map_err(dberr)?;
            rows.collect::<rusqlite::Result<_>>().map_err(dberr)?
        };
        for id in &r_ids {
            tx_transition_restore(
                &tx,
                &JobId::parse(id)?,
                RestoreStatus::Pending,
                Some("recovered after interruption"),
            )?;
        }
        tx.commit().map_err(dberr)?;
        Ok((ids.len() + r_ids.len()) as u64)
    }

    /// Final step of a backup job, in ONE transaction: record the verified
    /// manifest copy and move Verifying -> Completed.
    pub fn complete_backup_job(
        &mut self,
        id: &JobId,
        manifest_id: &str,
        target: &TargetId,
        locator: &str,
    ) -> Result<()> {
        let tx = self.conn.transaction().map_err(dberr)?;
        tx.execute(
            "INSERT INTO manifest_copies(manifest_id,target_id,remote_locator,status,verified_at) VALUES (?1,?2,?3,'verified',?4)
             ON CONFLICT(manifest_id,target_id) DO UPDATE SET remote_locator=excluded.remote_locator, status='verified', verified_at=excluded.verified_at",
            params![manifest_id, target.to_string(), locator, now_rfc3339()],
        )
        .map_err(dberr)?;
        tx_transition_backup(
            &tx,
            id,
            JobStatus::Completed,
            Some("all chunks and manifest verified"),
        )?;
        tx.execute(
            "UPDATE backup_jobs SET error_code=NULL, error_message=NULL, next_retry_at=NULL WHERE id=?1",
            [id.to_string()],
        )
        .map_err(dberr)?;
        tx.commit().map_err(dberr)
    }

    pub fn job_events(&self, id: &JobId) -> Result<Vec<JobEvent>> {
        let mut st = self
            .conn
            .prepare(
                "SELECT from_status,to_status,reason FROM job_events WHERE job_id=?1 ORDER BY id",
            )
            .map_err(dberr)?;
        let rows = st
            .query_map([id.to_string()], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .map_err(dberr)?;
        rows.collect::<rusqlite::Result<_>>().map_err(dberr)
    }

    // ---------------- restore jobs ----------------

    pub fn create_restore_job(
        &mut self,
        version: &VersionId,
        source: Option<&TargetId>,
        destination: &str,
        temp_path: &str,
        chunks_total: u64,
    ) -> Result<JobId> {
        let tx = self.conn.transaction().map_err(dberr)?;
        let id = JobId::new();
        let now = now_rfc3339();
        tx.execute(
            "INSERT INTO restore_jobs(id,version_id,source_target_id,destination,temp_path,status,chunks_total,created_at,updated_at) VALUES (?1,?2,?3,?4,?5,'Pending',?6,?7,?7)",
            params![id.to_string(), version.to_string(), source.map(|s| s.to_string()), destination, temp_path, chunks_total as i64, now],
        )
        .map_err(dberr)?;
        event(&tx, "restore", &id, None, "Pending", Some("created"))?;
        tx.commit().map_err(dberr)?;
        Ok(id)
    }

    pub fn restore_job(&self, id: &JobId) -> Result<RestoreJobRow> {
        self.conn
            .query_row(
                &format!("SELECT {RJOB_COLS} FROM restore_jobs WHERE id=?1"),
                [id.to_string()],
                rjob_row,
            )
            .optional()
            .map_err(dberr)?
            .ok_or_else(|| Error::NotFound(format!("restore job {id}")))
    }

    pub fn restore_jobs(&self) -> Result<Vec<RestoreJobRow>> {
        let mut st = self
            .conn
            .prepare(&format!(
                "SELECT {RJOB_COLS} FROM restore_jobs ORDER BY created_at"
            ))
            .map_err(dberr)?;
        let rows = st.query_map([], rjob_row).map_err(dberr)?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(dberr)
    }

    pub fn transition_restore_job(
        &mut self,
        id: &JobId,
        to: RestoreStatus,
        reason: Option<&str>,
    ) -> Result<()> {
        let tx = self.conn.transaction().map_err(dberr)?;
        tx_transition_restore(&tx, id, to, reason)?;
        tx.commit().map_err(dberr)
    }

    pub fn fail_restore_job(&mut self, id: &JobId, err: &Error) -> Result<()> {
        let tx = self.conn.transaction().map_err(dberr)?;
        tx_transition_restore(&tx, id, RestoreStatus::Failed, Some(err.code().as_str()))?;
        tx.execute(
            "UPDATE restore_jobs SET error_code=?2, error_message=?3 WHERE id=?1",
            params![id.to_string(), err.code().as_str(), err.to_string()],
        )
        .map_err(dberr)?;
        tx.commit().map_err(dberr)
    }

    /// Mark a chunk as durably written into the temp file.
    pub fn mark_restore_chunk(&mut self, id: &JobId, index: u64) -> Result<()> {
        let tx = self.conn.transaction().map_err(dberr)?;
        tx.execute(
            "INSERT OR IGNORE INTO restore_chunks(restore_job_id,chunk_index,written_at) VALUES (?1,?2,?3)",
            params![id.to_string(), index as i64, now_rfc3339()],
        )
        .map_err(dberr)?;
        tx.execute(
            "UPDATE restore_jobs SET chunks_done=(SELECT COUNT(*) FROM restore_chunks WHERE restore_job_id=?1),
               progress=CAST((SELECT COUNT(*) FROM restore_chunks WHERE restore_job_id=?1) AS REAL)/MAX(chunks_total,1),
               updated_at=?2 WHERE id=?1",
            params![id.to_string(), now_rfc3339()],
        )
        .map_err(dberr)?;
        tx.commit().map_err(dberr)
    }

    pub fn restore_done_indices(&self, id: &JobId) -> Result<HashSet<u64>> {
        let mut st = self
            .conn
            .prepare("SELECT chunk_index FROM restore_chunks WHERE restore_job_id=?1")
            .map_err(dberr)?;
        let rows = st
            .query_map([id.to_string()], |r| r.get::<_, i64>(0))
            .map_err(dberr)?;
        rows.map(|r| r.map(|v| v as u64))
            .collect::<rusqlite::Result<_>>()
            .map_err(dberr)
    }

    pub fn reset_restore_chunks(&mut self, id: &JobId) -> Result<()> {
        self.conn
            .execute(
                "DELETE FROM restore_chunks WHERE restore_job_id=?1",
                [id.to_string()],
            )
            .map_err(dberr)?;
        self.conn
            .execute(
                "UPDATE restore_jobs SET chunks_done=0, progress=0 WHERE id=?1",
                [id.to_string()],
            )
            .map_err(dberr)?;
        Ok(())
    }

    /// Verifying -> Completed with the final path, in one transaction.
    pub fn complete_restore_job(&mut self, id: &JobId, final_path: &str) -> Result<()> {
        let tx = self.conn.transaction().map_err(dberr)?;
        tx.execute(
            "UPDATE restore_jobs SET final_path=?2, completed_at=?3, progress=1.0 WHERE id=?1",
            params![id.to_string(), final_path, now_rfc3339()],
        )
        .map_err(dberr)?;
        tx_transition_restore(
            &tx,
            id,
            RestoreStatus::Completed,
            Some("final SHA-256 verified"),
        )?;
        tx.commit().map_err(dberr)
    }
}

fn tx_transition_restore(
    tx: &Transaction,
    id: &JobId,
    to: RestoreStatus,
    reason: Option<&str>,
) -> Result<()> {
    let cur: String = tx
        .query_row(
            "SELECT status FROM restore_jobs WHERE id=?1",
            [id.to_string()],
            |r| r.get(0),
        )
        .optional()
        .map_err(dberr)?
        .ok_or_else(|| Error::NotFound(format!("restore job {id}")))?;
    let from: RestoreStatus = cur.parse()?;
    if !from.can_transition_to(to) {
        return Err(Error::InvalidTransition {
            from: from.as_str().into(),
            to: to.as_str().into(),
        });
    }
    tx.execute(
        "UPDATE restore_jobs SET status=?2, updated_at=?3 WHERE id=?1",
        params![id.to_string(), to.as_str(), now_rfc3339()],
    )
    .map_err(dberr)?;
    event(tx, "restore", id, Some(from.as_str()), to.as_str(), reason)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::*;
    use tv_core::AssetId;

    fn seed(db: &mut Db) -> (VersionId, TargetId) {
        db.insert_master_key(1, "argon2id-v19", "{}", &[0u8; 16], &[0u8; 60])
            .unwrap();
        let t = TargetRow {
            id: TargetId::new(),
            kind: "local".into(),
            name: "pc".into(),
            config_json: "{}".into(),
            chunk_size: 1 << 20,
            max_object_size: None,
            enabled: true,
            required: true,
        };
        db.add_target(&t).unwrap();
        let a = AssetRow {
            id: AssetId::new(),
            original_name: "a.jpg".into(),
            source_root: Some("/r".into()),
            source_path: Some("/r/a.jpg".into()),
            mime_type: None,
            media_type: "photo".into(),
            deleted_at: None,
        };
        db.insert_asset(&a).unwrap();
        let v = VersionRow {
            id: VersionId::new(),
            asset_id: a.id,
            version_number: 1,
            sha256: "00".repeat(32),
            file_size: 10,
            source_mtime_ns: None,
            chunk_size: 1 << 20,
            chunk_count: 1,
            key_version: 1,
            wrapped_dek: Some(vec![0; 60]),
            dedup_of: None,
            created_at: now_rfc3339(),
        };
        db.insert_version(&v).unwrap();
        (v.id, t.id)
    }

    #[test]
    fn transitions_are_validated_and_audited() {
        let mut db = Db::open_in_memory().unwrap();
        let (v, t) = seed(&mut db);
        let j = db.create_backup_job(&v, &t, 1).unwrap();
        assert_eq!(db.create_backup_job(&v, &t, 1).unwrap(), j, "idempotent");
        db.transition_backup_job(&j, JobStatus::Uploading, None)
            .unwrap();
        let err = db
            .transition_backup_job(&j, JobStatus::Completed, None)
            .unwrap_err();
        assert!(matches!(err, Error::InvalidTransition { .. }));
        assert_eq!(
            db.backup_job(&j).unwrap().status,
            JobStatus::Uploading,
            "failed transition leaves state unchanged"
        );
        db.transition_backup_job(&j, JobStatus::Verifying, None)
            .unwrap();
        let ev = db.job_events(&j).unwrap();
        assert_eq!(ev.len(), 3);
        assert_eq!(ev[2].1, "Verifying");
    }

    #[test]
    fn crash_recovery_and_retry_scheduling() {
        let mut db = Db::open_in_memory().unwrap();
        let (v, t) = seed(&mut db);
        let j = db.create_backup_job(&v, &t, 1).unwrap();
        db.transition_backup_job(&j, JobStatus::Uploading, None)
            .unwrap();
        assert_eq!(db.recover_interrupted_jobs().unwrap(), 1);
        assert_eq!(db.backup_job(&j).unwrap().status, JobStatus::Pending);

        db.transition_backup_job(&j, JobStatus::Uploading, None)
            .unwrap();
        db.fail_backup_job(
            &j,
            JobStatus::Failed,
            &Error::storage(tv_core::StorageErrorKind::Other, "x"),
        )
        .unwrap();
        let row = db.backup_job(&j).unwrap();
        assert_eq!((row.status, row.attempts), (JobStatus::Failed, 1));
        assert_eq!(row.error_code.as_deref(), Some("STORAGE_OTHER"));
        // not runnable yet: retry is scheduled in the future
        assert!(db.runnable_backup_jobs().unwrap().is_empty());
        db.conn
            .execute(
                "UPDATE backup_jobs SET next_retry_at='2000-01-01T00:00:00.000Z'",
                [],
            )
            .unwrap();
        assert_eq!(db.runnable_backup_jobs().unwrap().len(), 1);
        // permanent errors are never auto-retried
        db.conn
            .execute("UPDATE backup_jobs SET error_code='SOURCE_CHANGED'", [])
            .unwrap();
        assert!(db.runnable_backup_jobs().unwrap().is_empty());
    }

    #[test]
    fn backoff_is_bounded() {
        assert_eq!(retry_backoff_secs(1), 30);
        assert_eq!(retry_backoff_secs(2), 60);
        assert_eq!(retry_backoff_secs(100), 6 * 3600);
    }
}

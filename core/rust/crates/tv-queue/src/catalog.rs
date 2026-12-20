//! Catalog: vault, keys, devices, targets, assets, versions, chunks, copies.

use rusqlite::{params, OptionalExtension, Row};
use std::collections::HashSet;
use tv_core::time::now_rfc3339;
use tv_core::{AssetId, ChunkId, Error, JobId, Result, TargetId, VaultId, VersionId};

use crate::{dberr, Db};

#[derive(Clone, Debug)]
pub struct TargetRow {
    pub id: TargetId,
    pub kind: String,
    pub name: String,
    pub config_json: String,
    pub chunk_size: u64,
    pub max_object_size: Option<u64>,
    pub enabled: bool,
    pub required: bool,
}

#[derive(Clone, Debug)]
pub struct AssetRow {
    pub id: AssetId,
    pub original_name: String,
    pub source_root: Option<String>,
    pub source_path: Option<String>,
    pub mime_type: Option<String>,
    pub media_type: String,
    pub deleted_at: Option<String>,
}

#[derive(Clone, Debug)]
pub struct VersionRow {
    pub id: VersionId,
    pub asset_id: AssetId,
    pub version_number: u32,
    pub sha256: String,
    pub file_size: u64,
    pub source_mtime_ns: Option<i64>,
    pub chunk_size: u64,
    pub chunk_count: u64,
    pub key_version: u32,
    pub wrapped_dek: Option<Vec<u8>>,
    pub dedup_of: Option<VersionId>,
    pub created_at: String,
}

#[derive(Clone, Debug)]
pub struct ChunkRow {
    pub id: ChunkId,
    pub version_id: VersionId,
    pub index: u64,
    pub offset: u64,
    pub len: u64,
    pub plaintext_hash: String,
    pub ciphertext_hash: String,
    pub ciphertext_size: u64,
    pub nonce: Vec<u8>,
    pub auth_tag: Vec<u8>,
    pub key_version: u32,
}

#[derive(Clone, Debug)]
pub struct ImportedChunk {
    pub index: u64,
    pub offset: u64,
    pub len: u64,
    pub plaintext_hash: String,
    pub ciphertext_hash: String,
    pub ciphertext_size: u64,
    pub nonce: Vec<u8>,
}

#[derive(Clone, Debug)]
pub struct ImportedVersion {
    pub asset_id: AssetId,
    pub version_id: VersionId,
    pub version_number: u32,
    pub name: String,
    pub media_type: String,
    pub mime_type: Option<String>,
    pub sha256: String,
    pub file_size: u64,
    pub source_mtime_ns: Option<i64>,
    pub chunk_size: u64,
    pub key_version: u32,
    pub wrapped_dek: Vec<u8>,
    pub created_at: String,
    pub chunks: Vec<ImportedChunk>,
    pub manifest_format: u16,
    pub manifest_payload: Vec<u8>,
    pub manifest_hash: String,
    pub manifest_locator: String,
    pub target_id: TargetId,
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct DashboardStats {
    pub versions: u64,
    pub versions_backed_up: u64,
    pub photos_backed_up: u64,
    pub videos_backed_up: u64,
    pub documents_backed_up: u64,
    pub original_bytes: u64,
    pub stored_unique_bytes: u64,
    pub jobs_pending: u64,
    pub jobs_waiting: u64,
    pub jobs_failed: u64,
    pub last_backup_at: Option<String>,
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct VersionListItem {
    pub version_id: String,
    pub name: String,
    pub media_type: String,
    pub size: u64,
    pub version_number: u32,
    pub created_at: String,
    pub source_mtime_ns: Option<i64>,
    pub verified: bool,
    pub dedup: bool,
}

#[derive(Clone, Debug)]
pub struct FileIndexRow {
    pub source_root: String,
    pub relative_path: String,
    pub size: u64,
    pub mtime_ns: i64,
    pub asset_id: Option<AssetId>,
    pub last_sha256: Option<String>,
}

pub(crate) fn uuid_col<T>(r: &Row, i: usize, f: fn(&str) -> Result<T>) -> rusqlite::Result<T> {
    let s: String = r.get(i)?;
    f(&s).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(i, rusqlite::types::Type::Text, Box::new(e))
    })
}

fn opt_uuid_col<T>(r: &Row, i: usize, f: fn(&str) -> Result<T>) -> rusqlite::Result<Option<T>> {
    let s: Option<String> = r.get(i)?;
    s.map(|s| {
        f(&s).map_err(|e| {
            rusqlite::Error::FromSqlConversionFailure(i, rusqlite::types::Type::Text, Box::new(e))
        })
    })
    .transpose()
}

const TARGET_COLS: &str = "id,type,name,config_json,chunk_size,max_object_size,enabled,required";
fn target_row(r: &Row) -> rusqlite::Result<TargetRow> {
    Ok(TargetRow {
        id: uuid_col(r, 0, TargetId::parse)?,
        kind: r.get(1)?,
        name: r.get(2)?,
        config_json: r.get(3)?,
        chunk_size: r.get::<_, i64>(4)? as u64,
        max_object_size: r.get::<_, Option<i64>>(5)?.map(|v| v as u64),
        enabled: r.get::<_, i64>(6)? == 1,
        required: r.get::<_, i64>(7)? == 1,
    })
}

const VERSION_COLS: &str = "id,asset_id,version_number,sha256,file_size,source_mtime_ns,chunk_size,chunk_count,key_version,wrapped_dek,dedup_of,created_at";
fn version_row(r: &Row) -> rusqlite::Result<VersionRow> {
    Ok(VersionRow {
        id: uuid_col(r, 0, VersionId::parse)?,
        asset_id: uuid_col(r, 1, AssetId::parse)?,
        version_number: r.get(2)?,
        sha256: r.get(3)?,
        file_size: r.get::<_, i64>(4)? as u64,
        source_mtime_ns: r.get(5)?,
        chunk_size: r.get::<_, i64>(6)? as u64,
        chunk_count: r.get::<_, i64>(7)? as u64,
        key_version: r.get(8)?,
        wrapped_dek: r.get(9)?,
        dedup_of: opt_uuid_col(r, 10, VersionId::parse)?,
        created_at: r.get(11)?,
    })
}

const ASSET_COLS: &str = "id,original_name,source_root,source_path,mime_type,media_type,deleted_at";
fn asset_row(r: &Row) -> rusqlite::Result<AssetRow> {
    Ok(AssetRow {
        id: uuid_col(r, 0, AssetId::parse)?,
        original_name: r.get(1)?,
        source_root: r.get(2)?,
        source_path: r.get(3)?,
        mime_type: r.get(4)?,
        media_type: r.get(5)?,
        deleted_at: r.get(6)?,
    })
}

pub(crate) const CHUNK_COLS: &str = "id,version_id,chunk_index,file_offset,plaintext_length,plaintext_hash,ciphertext_hash,ciphertext_size,nonce,auth_tag,key_version";
pub(crate) fn chunk_row(r: &Row) -> rusqlite::Result<ChunkRow> {
    Ok(ChunkRow {
        id: uuid_col(r, 0, ChunkId::parse)?,
        version_id: uuid_col(r, 1, VersionId::parse)?,
        index: r.get::<_, i64>(2)? as u64,
        offset: r.get::<_, i64>(3)? as u64,
        len: r.get::<_, i64>(4)? as u64,
        plaintext_hash: r.get(5)?,
        ciphertext_hash: r.get(6)?,
        ciphertext_size: r.get::<_, i64>(7)? as u64,
        nonce: r.get(8)?,
        auth_tag: r.get(9)?,
        key_version: r.get(10)?,
    })
}

impl Db {
    // ---------------- vault & keys ----------------

    pub fn insert_vault(
        &self,
        id: &VaultId,
        protocol_version: u16,
        header_json: &str,
    ) -> Result<()> {
        self.conn
            .execute(
                "INSERT INTO vault(id,protocol_version,vault_header_json,created_at) VALUES (?1,?2,?3,?4)",
                params![id.to_string(), protocol_version, header_json, now_rfc3339()],
            )
            .map_err(dberr)?;
        Ok(())
    }

    pub fn vault(&self) -> Result<Option<(VaultId, String)>> {
        self.conn
            .query_row("SELECT id, vault_header_json FROM vault", [], |r| {
                Ok((uuid_col(r, 0, VaultId::parse)?, r.get(1)?))
            })
            .optional()
            .map_err(dberr)
    }

    pub fn insert_master_key(
        &self,
        key_version: u32,
        kdf: &str,
        kdf_params_json: &str,
        salt: &[u8],
        wrapped: &[u8],
    ) -> Result<()> {
        self.conn
            .execute(
                "INSERT INTO key_metadata(id,key_version,purpose,algorithm,kdf,kdf_params_json,salt,wrapped_key,status,created_at)
                 VALUES (?1,?2,'master','AES-256-GCM',?3,?4,?5,?6,'active',?7)",
                params![JobId::new().to_string(), key_version, kdf, kdf_params_json, salt, wrapped, now_rfc3339()],
            )
            .map_err(dberr)?;
        Ok(())
    }

    pub fn active_key_version(&self) -> Result<u32> {
        self.conn
            .query_row(
                "SELECT MAX(key_version) FROM key_metadata WHERE status='active'",
                [],
                |r| r.get::<_, Option<u32>>(0),
            )
            .map_err(dberr)?
            .ok_or_else(|| Error::NotFound("no active master key; run `init` first".into()))
    }

    pub fn ensure_this_device(&self, name: &str, platform: &str) -> Result<String> {
        if let Some(id) = self
            .conn
            .query_row(
                "SELECT id FROM devices WHERE status='this_device'",
                [],
                |r| r.get::<_, String>(0),
            )
            .optional()
            .map_err(dberr)?
        {
            return Ok(id);
        }
        let id = JobId::new().to_string();
        self.conn
            .execute(
                "INSERT INTO devices(id,name,platform,status,created_at) VALUES (?1,?2,?3,'this_device',?4)",
                params![id, name, platform, now_rfc3339()],
            )
            .map_err(dberr)?;
        Ok(id)
    }

    // ---------------- targets ----------------

    pub fn add_target(&self, t: &TargetRow) -> Result<()> {
        self.conn
            .execute(
                &format!("INSERT INTO storage_targets({TARGET_COLS},created_at) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)"),
                params![
                    t.id.to_string(), t.kind, t.name, t.config_json, t.chunk_size as i64,
                    t.max_object_size.map(|v| v as i64), t.enabled as i64, t.required as i64, now_rfc3339()
                ],
            )
            .map_err(dberr)?;
        Ok(())
    }

    pub fn targets(&self, enabled_only: bool) -> Result<Vec<TargetRow>> {
        let sql = format!(
            "SELECT {TARGET_COLS} FROM storage_targets {} ORDER BY created_at",
            if enabled_only { "WHERE enabled=1" } else { "" }
        );
        let mut st = self.conn.prepare(&sql).map_err(dberr)?;
        let rows = st.query_map([], target_row).map_err(dberr)?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(dberr)
    }

    pub fn target(&self, id: &TargetId) -> Result<TargetRow> {
        self.conn
            .query_row(
                &format!("SELECT {TARGET_COLS} FROM storage_targets WHERE id=?1"),
                [id.to_string()],
                target_row,
            )
            .optional()
            .map_err(dberr)?
            .ok_or_else(|| Error::NotFound(format!("storage target {id}")))
    }

    pub fn target_by_name(&self, name: &str) -> Result<TargetRow> {
        self.conn
            .query_row(
                &format!("SELECT {TARGET_COLS} FROM storage_targets WHERE name=?1"),
                [name],
                target_row,
            )
            .optional()
            .map_err(dberr)?
            .ok_or_else(|| Error::NotFound(format!("storage target named {name}")))
    }

    pub fn set_target_config(&self, id: &TargetId, config_json: &str) -> Result<()> {
        let n = self
            .conn
            .execute(
                "UPDATE storage_targets SET config_json=?2 WHERE id=?1",
                params![id.to_string(), config_json],
            )
            .map_err(dberr)?;
        if n == 0 {
            return Err(Error::NotFound(format!("storage target {id}")));
        }
        Ok(())
    }

    pub fn set_target_health(&self, id: &TargetId, health: &str) -> Result<()> {
        self.conn
            .execute(
                "UPDATE storage_targets SET last_health=?2, last_health_at=?3 WHERE id=?1",
                params![id.to_string(), health, now_rfc3339()],
            )
            .map_err(dberr)?;
        Ok(())
    }

    // ---------------- file index (scanner) ----------------

    pub fn file_index_get(&self, root: &str, rel: &str) -> Result<Option<FileIndexRow>> {
        self.conn
            .query_row(
                "SELECT source_root,relative_path,size,mtime_ns,asset_id,last_sha256 FROM file_index WHERE source_root=?1 AND relative_path=?2",
                params![root, rel],
                |r| {
                    Ok(FileIndexRow {
                        source_root: r.get(0)?,
                        relative_path: r.get(1)?,
                        size: r.get::<_, i64>(2)? as u64,
                        mtime_ns: r.get(3)?,
                        asset_id: opt_uuid_col(r, 4, AssetId::parse)?,
                        last_sha256: r.get(5)?,
                    })
                },
            )
            .optional()
            .map_err(dberr)
    }

    pub fn file_index_upsert(&self, f: &FileIndexRow) -> Result<()> {
        self.conn
            .execute(
                "INSERT INTO file_index(source_root,relative_path,size,mtime_ns,asset_id,last_sha256,last_scanned_at,missing_since)
                 VALUES (?1,?2,?3,?4,?5,?6,?7,NULL)
                 ON CONFLICT(source_root,relative_path) DO UPDATE SET size=excluded.size, mtime_ns=excluded.mtime_ns,
                   asset_id=excluded.asset_id, last_sha256=excluded.last_sha256, last_scanned_at=excluded.last_scanned_at,
                   missing_since=NULL",
                params![
                    f.source_root, f.relative_path, f.size as i64, f.mtime_ns,
                    f.asset_id.map(|a| a.to_string()), f.last_sha256, now_rfc3339()
                ],
            )
            .map_err(dberr)?;
        Ok(())
    }

    /// Mark index entries not seen in this scan as missing. Backups are NOT
    /// touched — a deleted source never deletes a backup.
    pub fn file_index_mark_missing(&self, root: &str, seen: &HashSet<String>) -> Result<u64> {
        let mut st = self
            .conn
            .prepare("SELECT relative_path FROM file_index WHERE source_root=?1 AND missing_since IS NULL")
            .map_err(dberr)?;
        let all: Vec<String> = st
            .query_map([root], |r| r.get(0))
            .map_err(dberr)?
            .collect::<rusqlite::Result<_>>()
            .map_err(dberr)?;
        let now = now_rfc3339();
        let mut n = 0;
        for rel in all.iter().filter(|r| !seen.contains(*r)) {
            self.conn
                .execute(
                    "UPDATE file_index SET missing_since=?3 WHERE source_root=?1 AND relative_path=?2",
                    params![root, rel, now],
                )
                .map_err(dberr)?;
            n += 1;
        }
        Ok(n)
    }

    // ---------------- assets & versions ----------------

    pub fn insert_asset(&self, a: &AssetRow) -> Result<()> {
        self.conn
            .execute(
                &format!(
                    "INSERT INTO assets({ASSET_COLS},created_at) VALUES (?1,?2,?3,?4,?5,?6,?7,?8)"
                ),
                params![
                    a.id.to_string(),
                    a.original_name,
                    a.source_root,
                    a.source_path,
                    a.mime_type,
                    a.media_type,
                    a.deleted_at,
                    now_rfc3339()
                ],
            )
            .map_err(dberr)?;
        Ok(())
    }

    pub fn asset(&self, id: &AssetId) -> Result<AssetRow> {
        self.conn
            .query_row(
                &format!("SELECT {ASSET_COLS} FROM assets WHERE id=?1"),
                [id.to_string()],
                asset_row,
            )
            .optional()
            .map_err(dberr)?
            .ok_or_else(|| Error::NotFound(format!("asset {id}")))
    }

    pub fn asset_by_path(&self, root: &str, abs: &str) -> Result<Option<AssetId>> {
        self.conn
            .query_row(
                "SELECT id FROM assets WHERE source_root=?1 AND source_path=?2",
                params![root, abs],
                |r| uuid_col(r, 0, AssetId::parse),
            )
            .optional()
            .map_err(dberr)
    }

    pub fn asset_by_source_path(&self, abs: &str) -> Result<Option<AssetId>> {
        self.conn
            .query_row(
                "SELECT id FROM assets WHERE source_path=?1 ORDER BY created_at DESC LIMIT 1",
                params![abs],
                |r| uuid_col(r, 0, AssetId::parse),
            )
            .optional()
            .map_err(dberr)
    }

    pub fn next_version_number(&self, asset: &AssetId) -> Result<u32> {
        self.conn
            .query_row(
                "SELECT COALESCE(MAX(version_number),0)+1 FROM asset_versions WHERE asset_id=?1",
                [asset.to_string()],
                |r| r.get(0),
            )
            .map_err(dberr)
    }

    pub fn insert_version(&self, v: &VersionRow) -> Result<()> {
        self.conn
            .execute(
                &format!("INSERT INTO asset_versions({VERSION_COLS}) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)"),
                params![
                    v.id.to_string(), v.asset_id.to_string(), v.version_number, v.sha256, v.file_size as i64,
                    v.source_mtime_ns, v.chunk_size as i64, v.chunk_count as i64, v.key_version, v.wrapped_dek,
                    v.dedup_of.map(|d| d.to_string()), v.created_at
                ],
            )
            .map_err(dberr)?;
        Ok(())
    }

    pub fn version(&self, id: &VersionId) -> Result<VersionRow> {
        self.conn
            .query_row(
                &format!("SELECT {VERSION_COLS} FROM asset_versions WHERE id=?1"),
                [id.to_string()],
                version_row,
            )
            .optional()
            .map_err(dberr)?
            .ok_or_else(|| Error::NotFound(format!("version {id}")))
    }

    pub fn latest_version(&self, asset: &AssetId) -> Result<Option<VersionRow>> {
        self.conn
            .query_row(
                &format!("SELECT {VERSION_COLS} FROM asset_versions WHERE asset_id=?1 ORDER BY version_number DESC LIMIT 1"),
                [asset.to_string()],
                version_row,
            )
            .optional()
            .map_err(dberr)
    }

    /// A stored (non-dedup) version with identical content, if any.
    pub fn find_content_version(&self, sha256: &str, size: u64) -> Result<Option<VersionRow>> {
        self.conn
            .query_row(
                &format!("SELECT {VERSION_COLS} FROM asset_versions WHERE sha256=?1 AND file_size=?2 AND dedup_of IS NULL ORDER BY created_at LIMIT 1"),
                params![sha256, size as i64],
                version_row,
            )
            .optional()
            .map_err(dberr)
    }

    pub fn versions(&self) -> Result<Vec<VersionRow>> {
        let mut st = self
            .conn
            .prepare(&format!(
                "SELECT {VERSION_COLS} FROM asset_versions ORDER BY created_at"
            ))
            .map_err(dberr)?;
        let rows = st.query_map([], version_row).map_err(dberr)?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(dberr)
    }

    // ---------------- chunks & copies ----------------

    pub fn chunk(&self, version: &VersionId, index: u64) -> Result<Option<ChunkRow>> {
        self.conn
            .query_row(
                &format!("SELECT {CHUNK_COLS} FROM chunks WHERE version_id=?1 AND chunk_index=?2"),
                params![version.to_string(), index as i64],
                chunk_row,
            )
            .optional()
            .map_err(dberr)
    }

    pub fn chunks_for_version(&self, version: &VersionId) -> Result<Vec<ChunkRow>> {
        let mut st = self
            .conn
            .prepare(&format!(
                "SELECT {CHUNK_COLS} FROM chunks WHERE version_id=?1 ORDER BY chunk_index"
            ))
            .map_err(dberr)?;
        let rows = st
            .query_map([version.to_string()], chunk_row)
            .map_err(dberr)?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(dberr)
    }

    /// Chunk indices of `version` that have a *verified* copy on `target`.
    pub fn verified_chunk_indices(
        &self,
        version: &VersionId,
        target: &TargetId,
    ) -> Result<HashSet<u64>> {
        let mut st = self
            .conn
            .prepare(
                "SELECT c.chunk_index FROM chunks c JOIN backup_copies b ON b.chunk_id=c.id
                 WHERE c.version_id=?1 AND b.target_id=?2 AND b.status='verified'",
            )
            .map_err(dberr)?;
        let rows = st
            .query_map(params![version.to_string(), target.to_string()], |r| {
                r.get::<_, i64>(0)
            })
            .map_err(dberr)?;
        rows.map(|r| r.map(|v| v as u64))
            .collect::<rusqlite::Result<_>>()
            .map_err(dberr)
    }

    pub fn copy_locator(
        &self,
        chunk: &ChunkId,
        target: &TargetId,
    ) -> Result<Option<(String, String)>> {
        self.conn
            .query_row(
                "SELECT remote_locator,status FROM backup_copies WHERE chunk_id=?1 AND target_id=?2",
                params![chunk.to_string(), target.to_string()],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(dberr)
    }

    /// Record that a copy is no longer trustworthy (verification failed).
    pub fn mark_copy(
        &self,
        chunk: &ChunkId,
        target: &TargetId,
        status: &str,
        error: Option<&str>,
    ) -> Result<()> {
        self.conn
            .execute(
                "UPDATE backup_copies SET status=?3, last_error=?4, updated_at=?5 WHERE chunk_id=?1 AND target_id=?2",
                params![chunk.to_string(), target.to_string(), status, error, now_rfc3339()],
            )
            .map_err(dberr)?;
        Ok(())
    }

    /// One transaction: insert the chunk row (if new), upsert the verified
    /// copy on `target`, and bump the job's progress counter. Called only
    /// AFTER the destination confirmed and re-verified the bytes.
    pub fn commit_verified_chunk(
        &mut self,
        chunk: &ChunkRow,
        is_new: bool,
        target: &TargetId,
        locator: &str,
        job: &JobId,
    ) -> Result<()> {
        let tx = self.conn.transaction().map_err(dberr)?;
        let now = now_rfc3339();
        if is_new {
            tx.execute(
                &format!("INSERT INTO chunks({CHUNK_COLS},created_at) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)"),
                params![
                    chunk.id.to_string(), chunk.version_id.to_string(), chunk.index as i64, chunk.offset as i64,
                    chunk.len as i64, chunk.plaintext_hash, chunk.ciphertext_hash, chunk.ciphertext_size as i64,
                    chunk.nonce, chunk.auth_tag, chunk.key_version, now
                ],
            )
            .map_err(dberr)?;
        }
        tx.execute(
            "INSERT INTO backup_copies(id,chunk_id,target_id,remote_locator,status,attempts,verified_at,created_at,updated_at)
             VALUES (?1,?2,?3,?4,'verified',1,?5,?5,?5)
             ON CONFLICT(chunk_id,target_id) DO UPDATE SET remote_locator=excluded.remote_locator, status='verified',
               attempts=backup_copies.attempts+1, last_error=NULL, verified_at=excluded.verified_at, updated_at=excluded.updated_at",
            params![JobId::new().to_string(), chunk.id.to_string(), target.to_string(), locator, now],
        )
        .map_err(dberr)?;
        tx.execute(
            "UPDATE backup_jobs SET chunks_done=(SELECT COUNT(*) FROM chunks c JOIN backup_copies b ON b.chunk_id=c.id
               WHERE c.version_id=backup_jobs.version_id AND b.target_id=backup_jobs.target_id AND b.status='verified'),
               updated_at=?2 WHERE id=?1",
            params![job.to_string(), now],
        )
        .map_err(dberr)?;
        tx.commit().map_err(dberr)
    }

    // ---------------- manifests ----------------

    pub fn manifest_for_version(
        &self,
        version: &VersionId,
    ) -> Result<Option<(String, Vec<u8>, String)>> {
        self.conn
            .query_row(
                "SELECT id, encrypted_payload, ciphertext_hash FROM manifests WHERE version_id=?1",
                [version.to_string()],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()
            .map_err(dberr)
    }

    pub fn insert_manifest(
        &self,
        version: &VersionId,
        format: u16,
        key_version: u32,
        payload: &[u8],
        hash: &str,
    ) -> Result<String> {
        let id = JobId::new().to_string();
        self.conn
            .execute(
                "INSERT INTO manifests(id,version_id,manifest_format,key_version,encrypted_payload,ciphertext_hash,created_at)
                 VALUES (?1,?2,?3,?4,?5,?6,?7)",
                params![id, version.to_string(), format, key_version, payload, hash, now_rfc3339()],
            )
            .map_err(dberr)?;
        Ok(id)
    }

    pub fn manifest_locator(
        &self,
        version: &VersionId,
        target: &TargetId,
    ) -> Result<Option<String>> {
        self.conn
            .query_row(
                "SELECT mc.remote_locator FROM manifest_copies mc JOIN manifests m ON m.id=mc.manifest_id
                 WHERE m.version_id=?1 AND mc.target_id=?2 AND mc.status='verified'",
                params![version.to_string(), target.to_string()],
                |r| r.get(0),
            )
            .optional()
            .map_err(dberr)
    }

    // ---------------- catalog import (other devices' backups) ----------------

    pub fn version_exists(&self, id: &VersionId) -> Result<bool> {
        Ok(self
            .conn
            .query_row(
                "SELECT 1 FROM asset_versions WHERE id=?1",
                [id.to_string()],
                |_| Ok(()),
            )
            .optional()
            .map_err(dberr)?
            .is_some())
    }

    /// Record a version that another device backed up (found through its
    /// manifest on a destination) so it can be browsed and restored here.
    /// One transaction. Chunk auth tags are not in manifests: stored as zeros
    /// (the tag is verified from the object itself on restore).
    pub fn import_version(&mut self, imp: &ImportedVersion) -> Result<()> {
        let tx = self.conn.transaction().map_err(dberr)?;
        let now = now_rfc3339();
        tx.execute(
            &format!("INSERT INTO assets({ASSET_COLS},created_at) VALUES (?1,?2,NULL,NULL,?3,?4,NULL,?5)"),
            params![imp.asset_id.to_string(), imp.name, imp.mime_type, imp.media_type, now],
        )
        .or_else(|e| match e {
            rusqlite::Error::SqliteFailure(f, _) if f.code == rusqlite::ErrorCode::ConstraintViolation => Ok(0),
            e => Err(e),
        })
        .map_err(dberr)?;
        tx.execute(
            &format!("INSERT INTO asset_versions({VERSION_COLS}) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,NULL,?11)"),
            params![
                imp.version_id.to_string(), imp.asset_id.to_string(), imp.version_number, imp.sha256,
                imp.file_size as i64, imp.source_mtime_ns, imp.chunk_size as i64, imp.chunks.len() as i64,
                imp.key_version, imp.wrapped_dek, imp.created_at
            ],
        )
        .map_err(dberr)?;
        for c in &imp.chunks {
            tx.execute(
                &format!("INSERT INTO chunks({CHUNK_COLS},created_at) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)"),
                params![
                    ChunkId::new().to_string(), imp.version_id.to_string(), c.index as i64, c.offset as i64, c.len as i64,
                    c.plaintext_hash, c.ciphertext_hash, c.ciphertext_size as i64, c.nonce, vec![0u8; 16],
                    imp.key_version, now
                ],
            )
            .map_err(dberr)?;
        }
        let mid = JobId::new().to_string();
        tx.execute(
            "INSERT INTO manifests(id,version_id,manifest_format,key_version,encrypted_payload,ciphertext_hash,created_at) VALUES (?1,?2,?3,?4,?5,?6,?7)",
            params![mid, imp.version_id.to_string(), imp.manifest_format, imp.key_version, imp.manifest_payload, imp.manifest_hash, now],
        )
        .map_err(dberr)?;
        tx.execute(
            "INSERT INTO manifest_copies(manifest_id,target_id,remote_locator,status,verified_at) VALUES (?1,?2,?3,'verified',?4)",
            params![mid, imp.target_id.to_string(), imp.manifest_locator, now],
        )
        .map_err(dberr)?;
        let jid = JobId::new().to_string();
        tx.execute(
            "INSERT INTO backup_jobs(id,version_id,target_id,status,chunks_total,chunks_done,created_at,updated_at,completed_at)
             VALUES (?1,?2,?3,'Completed',?4,?4,?5,?5,?5)",
            params![jid, imp.version_id.to_string(), imp.target_id.to_string(), imp.chunks.len() as i64, now],
        )
        .map_err(dberr)?;
        tx.execute(
            "INSERT INTO job_events(job_kind,job_id,from_status,to_status,reason,created_at) VALUES ('backup',?1,NULL,'Completed','imported from destination manifest (backed up by another device)',?2)",
            params![jid, now],
        )
        .map_err(dberr)?;
        tx.commit().map_err(dberr)
    }

    // ---------------- reporting ----------------

    /// (version_id, required_targets, completed_targets)
    pub fn version_backup_status(&self, version: &VersionId) -> Result<(u64, u64)> {
        self.conn
            .query_row(
                "SELECT required_targets, completed_targets FROM v_version_backup_status WHERE version_id=?1",
                [version.to_string()],
                |r| Ok((r.get::<_, i64>(0)? as u64, r.get::<_, i64>(1)? as u64)),
            )
            .map_err(dberr)
    }

    /// Aggregate numbers for dashboards (UI processes call this without the engine lock).
    pub fn dashboard(&self) -> Result<DashboardStats> {
        let q = |sql: &str| -> Result<i64> {
            self.conn
                .query_row(sql, [], |r| r.get::<_, Option<i64>>(0))
                .map(|v| v.unwrap_or(0))
                .map_err(dberr)
        };
        let backed = "SELECT COUNT(*) FROM v_version_backup_status s JOIN asset_versions v ON v.id=s.version_id JOIN assets a ON a.id=v.asset_id WHERE s.required_targets>0 AND s.completed_targets>=s.required_targets";
        Ok(DashboardStats {
            versions: q("SELECT COUNT(*) FROM asset_versions")? as u64,
            versions_backed_up: q(backed)? as u64,
            photos_backed_up: q(&format!("{backed} AND a.media_type='photo'"))? as u64,
            videos_backed_up: q(&format!("{backed} AND a.media_type='video'"))? as u64,
            documents_backed_up: q(&format!("{backed} AND a.media_type='document'"))? as u64,
            original_bytes: q("SELECT SUM(file_size) FROM asset_versions")? as u64,
            stored_unique_bytes: q("SELECT SUM(file_size) FROM asset_versions WHERE dedup_of IS NULL")? as u64,
            jobs_pending: q("SELECT COUNT(*) FROM backup_jobs WHERE status IN ('Pending','Uploading','Verifying')")? as u64,
            jobs_waiting: q("SELECT COUNT(*) FROM backup_jobs WHERE status IN ('WaitingForStorage','WaitingForNetwork')")? as u64,
            jobs_failed: q("SELECT COUNT(*) FROM backup_jobs WHERE status='Failed'")? as u64,
            last_backup_at: self
                .conn
                .query_row("SELECT MAX(completed_at) FROM backup_jobs WHERE status='Completed'", [], |r| r.get(0))
                .map_err(dberr)?,
        })
    }

    /// Versions for a restore browser, newest first.
    pub fn version_list(
        &self,
        limit: u32,
        offset: u32,
        search: Option<&str>,
    ) -> Result<Vec<VersionListItem>> {
        let mut st = self
            .conn
            .prepare(
                "SELECT v.id, a.original_name, a.media_type, v.file_size, v.version_number, v.created_at, v.source_mtime_ns,
                        s.required_targets, s.completed_targets, v.dedup_of IS NOT NULL
                 FROM asset_versions v JOIN assets a ON a.id=v.asset_id JOIN v_version_backup_status s ON s.version_id=v.id
                 WHERE (?3 IS NULL OR a.original_name LIKE '%' || ?3 || '%')
                 ORDER BY COALESCE(v.source_mtime_ns,0) DESC, v.created_at DESC LIMIT ?1 OFFSET ?2",
            )
            .map_err(dberr)?;
        let rows = st
            .query_map(params![limit, offset, search], |r| {
                let req: i64 = r.get(7)?;
                let done: i64 = r.get(8)?;
                Ok(VersionListItem {
                    version_id: r.get(0)?,
                    name: r.get(1)?,
                    media_type: r.get(2)?,
                    size: r.get::<_, i64>(3)? as u64,
                    version_number: r.get(4)?,
                    created_at: r.get(5)?,
                    source_mtime_ns: r.get(6)?,
                    verified: req > 0 && done >= req,
                    dedup: r.get(9)?,
                })
            })
            .map_err(dberr)?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(dberr)
    }

    pub fn audit(&self, event_type: &str, details_json: Option<&str>) -> Result<()> {
        self.conn
            .execute(
                "INSERT INTO audit_logs(id,event_type,details_json,created_at) VALUES (?1,?2,?3,?4)",
                params![JobId::new().to_string(), event_type, details_json, now_rfc3339()],
            )
            .map_err(dberr)?;
        Ok(())
    }
}

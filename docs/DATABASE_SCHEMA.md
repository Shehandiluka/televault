# Database Schema (v1)

Source of truth: `database/migrations/0001_initial.up.sql` (rollback: `0001_initial.down.sql`). Embedded into `tv-queue` at compile time and applied transactionally on open; a database newer than the binary is refused.

Pragmas: `journal_mode=WAL`, `synchronous=FULL`, `foreign_keys=ON`, `busy_timeout=10s`.

## Changes vs. the initial draft schema (and why)
| Requirement | Change |
|---|---|
| Vault identity / recovery-kit versioning | new `vault` (singleton) table; `key_metadata` gains `purpose, kdf, kdf_params_json, salt, status, recovery_kit_version, retired_at` |
| Per-destination chunk status, multiple copies | `backup_copies` with `UNIQUE(chunk_id,target_id)`, status ∈ verified/corrupt/missing, attempts, last_error, updated_at |
| Chunk encryption metadata, nonce safety | `chunks.nonce` length-checked, `auth_tag NOT NULL`, `UNIQUE(version_id, nonce)` |
| File identity & dedup | `assets.source_root/source_path` unique; `asset_versions.dedup_of`, `wrapped_dek` (CHECK: exactly one of them), `chunk_size`, `chunk_count`, `source_mtime_ns`; index on (sha256,size) |
| Manifest versioning per target | `manifests` (one per version, `manifest_format`, payload, hash) + `manifest_copies` per target |
| Retry scheduling | `backup_jobs.attempts, max_attempts, next_retry_at, error_code, error_message`; `UNIQUE(version_id,target_id)` |
| Restore source selection / resume | `restore_jobs.source_target_id, temp_path, final_path, chunks_total/done`; `restore_chunks` |
| Audited state machine | `job_events` (from, to, reason, time); statuses constrained by CHECK |
| Incremental scanning | `file_index` (root, rel path, size, mtime_ns, last hash, missing_since) |
| Policy | `storage_targets.required`, `enabled`, `chunk_size`, `max_object_size`; view `v_version_backup_status` |
| Device sync checkpoints (P5) | `sync_checkpoints`; `sync_events.applied_at`; `devices.status` incl. revoked, `revoked_at` |
| Safe deletion | `assets.deleted_at` (source gone; backups kept). Deletion policies themselves: P7 |

## Tables
`schema_migrations`, `vault`, `devices`, `key_metadata`, `storage_targets`, `assets`, `asset_versions`, `chunks`, `backup_copies`, `manifests`, `manifest_copies`, `backup_jobs`, `restore_jobs`, `restore_chunks`, `job_events`, `file_index`, `sync_events`, `sync_checkpoints`, `audit_logs`; view `v_version_backup_status`.

## Invariants
* No plaintext key material in any column.
* A `backup_copies` row with status `verified` is written only after the destination re-read the object and the hash matched.
* `backup_jobs.status='Completed'` only via `Verifying` and only in the transaction that records the verified manifest copy.
* Tested: migrate up → down → up; reopen idempotent; WAL + FK on; newer-schema refusal; integrity_check.

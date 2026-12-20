-- TeleVault schema v1 (Phase 1). See docs/DATABASE_SCHEMA.md.
-- Conventions:
--   * IDs are UUIDv4 text. Timestamps are RFC 3339 UTC text.
--   * Hashes are lowercase hex SHA-256 text.
--   * No plaintext key material is ever stored. Only *wrapped* keys.
--   * Statuses are constrained with CHECK so invalid states cannot be written.

CREATE TABLE vault (
    id                TEXT PRIMARY KEY,
    singleton         INTEGER NOT NULL DEFAULT 1 UNIQUE CHECK (singleton = 1),
    protocol_version  INTEGER NOT NULL,
    vault_header_json TEXT    NOT NULL,          -- public params + wrapped master key (no secrets)
    created_at        TEXT    NOT NULL
);

CREATE TABLE devices (
    id           TEXT PRIMARY KEY,
    name         TEXT NOT NULL,
    platform     TEXT NOT NULL CHECK (platform IN ('windows','android','ios','linux','macos')),
    public_key   BLOB,                            -- device identity key (Phase 5)
    status       TEXT NOT NULL CHECK (status IN ('this_device','pending','authorized','revoked')),
    last_seen_at TEXT,
    created_at   TEXT NOT NULL,
    revoked_at   TEXT
);

CREATE TABLE key_metadata (
    id                   TEXT PRIMARY KEY,
    key_version          INTEGER NOT NULL UNIQUE,
    purpose              TEXT NOT NULL CHECK (purpose IN ('master')),
    algorithm            TEXT NOT NULL,            -- 'AES-256-GCM'
    kdf                  TEXT NOT NULL,            -- 'argon2id-v19'
    kdf_params_json      TEXT NOT NULL,
    salt                 BLOB NOT NULL,
    wrapped_key          BLOB NOT NULL,            -- nonce||ct||tag, never plaintext
    status               TEXT NOT NULL CHECK (status IN ('active','retired')),
    recovery_kit_version INTEGER,                  -- Phase 7
    created_at           TEXT NOT NULL,
    retired_at           TEXT
);

CREATE TABLE storage_targets (
    id               TEXT PRIMARY KEY,
    type             TEXT NOT NULL CHECK (type IN ('local','external_hdd','telegram','nas_smb')),
    name             TEXT NOT NULL UNIQUE,
    config_json      TEXT NOT NULL,                -- non-secret config only (secrets live in OS key storage)
    chunk_size       INTEGER NOT NULL CHECK (chunk_size >= 65536),
    max_object_size  INTEGER,
    enabled          INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0,1)),
    required         INTEGER NOT NULL DEFAULT 1 CHECK (required IN (0,1)),  -- part of the backup policy
    last_health      TEXT,
    last_health_at   TEXT,
    last_verified_at TEXT,
    created_at       TEXT NOT NULL
);

CREATE TABLE assets (
    id               TEXT PRIMARY KEY,
    original_name    TEXT NOT NULL,
    source_root      TEXT,
    source_path      TEXT,                          -- absolute path on the source device
    mime_type        TEXT,
    media_type       TEXT NOT NULL CHECK (media_type IN ('photo','video','document')),
    source_device_id TEXT REFERENCES devices(id),
    created_at       TEXT NOT NULL,
    deleted_at       TEXT,                          -- source deleted; backups are kept
    UNIQUE (source_root, source_path)
);

CREATE TABLE asset_versions (
    id                TEXT PRIMARY KEY,
    asset_id          TEXT NOT NULL REFERENCES assets(id),
    version_number    INTEGER NOT NULL CHECK (version_number >= 1),
    sha256            TEXT NOT NULL,
    file_size         INTEGER NOT NULL CHECK (file_size >= 0),
    source_mtime_ns   INTEGER,
    chunk_size        INTEGER NOT NULL,
    chunk_count       INTEGER NOT NULL,
    key_version       INTEGER NOT NULL REFERENCES key_metadata(key_version),
    wrapped_dek       BLOB,                          -- NULL for dedup versions
    dedup_of          TEXT REFERENCES asset_versions(id),  -- identical content already stored
    created_at        TEXT NOT NULL,
    UNIQUE (asset_id, version_number),
    CHECK ((dedup_of IS NULL) = (wrapped_dek IS NOT NULL))
);
CREATE INDEX idx_versions_sha ON asset_versions(sha256, file_size);

CREATE TABLE chunks (
    id                TEXT PRIMARY KEY,
    version_id        TEXT NOT NULL REFERENCES asset_versions(id),
    chunk_index       INTEGER NOT NULL CHECK (chunk_index >= 0),
    file_offset       INTEGER NOT NULL,
    plaintext_length  INTEGER NOT NULL,
    plaintext_hash    TEXT NOT NULL,
    ciphertext_hash   TEXT NOT NULL,
    ciphertext_size   INTEGER NOT NULL,
    nonce             BLOB NOT NULL CHECK (length(nonce) = 12),
    auth_tag          BLOB NOT NULL CHECK (length(auth_tag) = 16),
    key_version       INTEGER NOT NULL,
    created_at        TEXT NOT NULL,
    UNIQUE (version_id, chunk_index),
    UNIQUE (version_id, nonce)                      -- nonce uniqueness per DEK, enforced by the DB
);

CREATE TABLE backup_copies (
    id             TEXT PRIMARY KEY,
    chunk_id       TEXT NOT NULL REFERENCES chunks(id),
    target_id      TEXT NOT NULL REFERENCES storage_targets(id),
    remote_locator TEXT NOT NULL,
    status         TEXT NOT NULL CHECK (status IN ('verified','corrupt','missing')),
    attempts       INTEGER NOT NULL DEFAULT 1,
    last_error     TEXT,
    verified_at    TEXT,
    created_at     TEXT NOT NULL,
    updated_at     TEXT NOT NULL,
    UNIQUE (chunk_id, target_id)
);
CREATE INDEX idx_copies_target ON backup_copies(target_id, status);

CREATE TABLE manifests (
    id                TEXT PRIMARY KEY,
    version_id        TEXT NOT NULL UNIQUE REFERENCES asset_versions(id),
    manifest_format   INTEGER NOT NULL,
    key_version       INTEGER NOT NULL,
    encrypted_payload BLOB NOT NULL,                -- same bytes uploaded to every target
    ciphertext_hash   TEXT NOT NULL,
    created_at        TEXT NOT NULL
);

CREATE TABLE manifest_copies (
    manifest_id    TEXT NOT NULL REFERENCES manifests(id),
    target_id      TEXT NOT NULL REFERENCES storage_targets(id),
    remote_locator TEXT NOT NULL,
    status         TEXT NOT NULL CHECK (status IN ('verified','corrupt','missing')),
    verified_at    TEXT,
    PRIMARY KEY (manifest_id, target_id)
);

CREATE TABLE backup_jobs (
    id            TEXT PRIMARY KEY,
    version_id    TEXT NOT NULL REFERENCES asset_versions(id),
    target_id     TEXT NOT NULL REFERENCES storage_targets(id),
    status        TEXT NOT NULL CHECK (status IN (
                    'Pending','Scanning','Hashing','Encrypting','Chunking','Uploading','Verifying',
                    'Completed','Paused','Failed','Cancelled','WaitingForStorage','WaitingForNetwork')),
    attempts      INTEGER NOT NULL DEFAULT 0,
    max_attempts  INTEGER NOT NULL DEFAULT 10,
    next_retry_at TEXT,
    error_code    TEXT,
    error_message TEXT,
    chunks_total  INTEGER NOT NULL,
    chunks_done   INTEGER NOT NULL DEFAULT 0,
    created_at    TEXT NOT NULL,
    updated_at    TEXT NOT NULL,
    completed_at  TEXT,
    UNIQUE (version_id, target_id)
);
CREATE INDEX idx_jobs_status ON backup_jobs(status, next_retry_at);

CREATE TABLE restore_jobs (
    id            TEXT PRIMARY KEY,
    version_id    TEXT NOT NULL REFERENCES asset_versions(id),
    source_target_id TEXT REFERENCES storage_targets(id),
    destination   TEXT NOT NULL,                  -- destination directory
    temp_path     TEXT NOT NULL,
    final_path    TEXT,
    status        TEXT NOT NULL CHECK (status IN ('Pending','Downloading','Verifying','Completed','Failed','Paused','Cancelled')),
    chunks_total  INTEGER NOT NULL,
    chunks_done   INTEGER NOT NULL DEFAULT 0,
    progress      REAL NOT NULL DEFAULT 0,
    error_code    TEXT,
    error_message TEXT,
    created_at    TEXT NOT NULL,
    updated_at    TEXT NOT NULL,
    completed_at  TEXT
);

CREATE TABLE restore_chunks (
    restore_job_id TEXT NOT NULL REFERENCES restore_jobs(id) ON DELETE CASCADE,
    chunk_index    INTEGER NOT NULL,
    written_at     TEXT NOT NULL,
    PRIMARY KEY (restore_job_id, chunk_index)
);

CREATE TABLE job_events (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    job_kind    TEXT NOT NULL CHECK (job_kind IN ('backup','restore')),
    job_id      TEXT NOT NULL,
    from_status TEXT,
    to_status   TEXT NOT NULL,
    reason      TEXT,
    created_at  TEXT NOT NULL
);
CREATE INDEX idx_job_events_job ON job_events(job_id);

CREATE TABLE file_index (
    source_root    TEXT NOT NULL,
    relative_path  TEXT NOT NULL,
    size           INTEGER NOT NULL,
    mtime_ns       INTEGER NOT NULL,
    asset_id       TEXT REFERENCES assets(id),
    last_sha256    TEXT,
    last_scanned_at TEXT NOT NULL,
    missing_since  TEXT,
    PRIMARY KEY (source_root, relative_path)
);

-- Phase 5 (multi-device sync). Created now so the schema is reviewed as a whole.
CREATE TABLE sync_events (
    id                TEXT PRIMARY KEY,
    device_id         TEXT NOT NULL REFERENCES devices(id),
    sequence_number   INTEGER NOT NULL,
    event_type        TEXT NOT NULL,
    encrypted_payload BLOB NOT NULL,
    created_at        TEXT NOT NULL,
    applied_at        TEXT,
    UNIQUE (device_id, sequence_number)
);

CREATE TABLE sync_checkpoints (
    device_id            TEXT PRIMARY KEY REFERENCES devices(id),
    last_applied_sequence INTEGER NOT NULL DEFAULT 0,
    updated_at           TEXT NOT NULL
);

CREATE TABLE audit_logs (
    id           TEXT PRIMARY KEY,
    device_id    TEXT,
    event_type   TEXT NOT NULL,
    details_json TEXT,                              -- never filenames, keys or content
    created_at   TEXT NOT NULL
);

-- A version is "fully backed up" only when every enabled+required target has
-- a Completed job for it (or for the version it deduplicates to).
CREATE VIEW v_version_backup_status AS
SELECT v.id AS version_id,
       COALESCE(v.dedup_of, v.id) AS content_version_id,
       (SELECT COUNT(*) FROM storage_targets t WHERE t.enabled = 1 AND t.required = 1) AS required_targets,
       (SELECT COUNT(*) FROM backup_jobs j JOIN storage_targets t ON t.id = j.target_id
         WHERE j.version_id = COALESCE(v.dedup_of, v.id) AND j.status = 'Completed'
           AND t.enabled = 1 AND t.required = 1) AS completed_targets
FROM asset_versions v;

# Backup Protocol (v1)

## 1. Scan
For each regular file under the chosen root (symlinks not followed; TeleVault temp files skipped):
1. Look up `file_index(root, relative_path)`. Same size + mtime + known hash ⇒ unchanged (ensure jobs exist; nothing else).
2. Otherwise stream SHA-256. Re-stat; if size/mtime changed while hashing ⇒ file still being written ⇒ skip this round (`skipped_unstable`).
3. Same content as the asset's latest version ⇒ only update the index.
4. Content identical to any stored version ⇒ create a **dedup version** (`dedup_of`), no new chunks.
5. Else create a new version: random DEK, wrapped under the master key (AAD = version id + key version); create one `Pending` job per enabled target.
6. Index entries not seen are marked `missing_since`. **Backups are never deleted because a source file disappeared.**

## 2. Job state machine
```
Pending → Uploading → Verifying → Completed
   ↑  ↘        ↘ (pause/cancel/fail/wait)     ↑ only path to Completed
   │   Paused · Cancelled · Failed · WaitingForStorage · WaitingForNetwork
   └──────────── resume / retry / storage back / crash recovery ────────────┘
Verifying → Uploading (verification found a bad copy)
```
Also defined (reserved for the mobile pipeline): Scanning, Hashing, Chunking, Encrypting.
Rules enforced in code and tests: no `Completed` except from `Verifying`; `Completed`/`Cancelled` are terminal for automatic transitions; every transition is one SQLite transaction with a `job_events` row.

## 3. Uploading
Before starting: destination health check (absent ⇒ `WaitingForStorage`, nothing written); source size+mtime must equal the scanned version (else `SOURCE_CHANGED`, permanent until rescan).
For each chunk index without a *verified* copy on this target:
1. Re-check job state (a UI may have paused/cancelled it).
2. Read chunk → seal (new nonce, or stored nonce + plaintext-hash check, see CHUNKING_PROTOCOL §5).
3. `put_object` (local adapter: temp file → fsync → atomic rename → dir fsync).
4. `verify` = re-read from the destination, compare size and SHA-256.
5. **Commit** in one transaction: chunk row (if new) + verified copy + job progress.

Crash windows: before 5 ⇒ the chunk is redone (orphan replaced); after 5 ⇒ never redone.

## 4. Verifying and manifest
* For every chunk: download, ciphertext hash, AEAD decrypt with binding, plaintext hash; chain all plaintext into one SHA-256 and compare to the version hash.
* Failures ⇒ copy marked `corrupt`, back to `Uploading` for those chunks only (≤ 3 rounds, then `Failed/INTEGRITY_FAILED`).
* Manifest (TVM1 envelope, see `tv-manifest`): sealed once, stored in `manifests.encrypted_payload`, uploaded, read back, hash-checked, and **decrypted with the master key** to prove it is restorable. Then, in one transaction: manifest copy recorded + `Verifying → Completed`.

## 5. Error classification
| Code | Job goes to | Auto-retry |
|---|---|---|
| STORAGE_UNAVAILABLE, STORAGE_FULL, STORAGE_RATE_LIMITED | WaitingForStorage | when destination healthy |
| IO, STORAGE_CORRUPT, STORAGE_OTHER, INTERRUPTED | Failed | yes, backoff 30 s·2^n ≤ 6 h, max 10 attempts |
| SOURCE_CHANGED, INTEGRITY_FAILED, AUTH_FAILED, WRONG_PASSWORD, INVALID_INPUT | Failed | no (user/rescan action) |
| DATABASE | (not recorded — returned to caller) | — |

## 6. "Fully backed up"
`v_version_backup_status`: a version is fully backed up only when every **enabled + required** target has a `Completed` job for its content version. The UI must use this, never upload progress.

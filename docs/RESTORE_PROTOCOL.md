# Restore Protocol (v1)

1. **Choose source**: targets holding a *verified* manifest copy for the content version, healthy, ordered local → external HDD → NAS → Telegram.
2. **Open manifest** with the master key (unwrap DEK with AAD = version id + key version; AEAD over header + JSON). Validate structure: contiguous, ordered chunks; sizes consistent; safe file name (no separators, `..`, `:` or NUL).
3. **Capacity check**: free space ≥ remaining bytes + 32 MiB, else `LOCAL_DISK_FULL` before downloading.
4. **Temp file** `.televault-restore-<job>.part` in the destination folder, pre-sized (sparse).
5. For each chunk not recorded in `restore_chunks`: download → ciphertext SHA-256 → AEAD decrypt with binding → plaintext SHA-256 → write at offset → `fsync` → record progress (one transaction). If the temp file vanished, progress is reset.
6. **Verify**: stream SHA-256 of the whole temp file; mismatch ⇒ temp deleted, progress reset, `INTEGRITY_FAILED`. **Never reported as success.**
7. **Finalize**: rename to a non-colliding name (`name`, then `name (restored N).ext` — existing files are never overwritten), restore mtime (best effort), fsync directory.

Memory: one chunk. Resumable across crashes/reboots via `restore_jobs` + `restore_chunks` (`televault restore-resume <job>`).

**Disaster recovery (no database)**: `televault recover --target-path <dir> --out <dir>` reads `vault.tvk`, unlocks with the password, enumerates manifests, locates chunks by logical key and restores everything with the same verification steps (progress kept in memory only; an interrupted recovery restarts per file).

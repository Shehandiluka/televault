# TeleVault Architecture

Status: Phase 1 implemented (local backup engine). Later phases are designed here but not built.

## 1. Principles

1. **The original is sacred.** TeleVault only ever *reads* source files. It never modifies, compresses, transcodes, renames or deletes them.
2. **Local-first.** Everything works with no network and no cloud backend. Telegram is one optional destination, never the source of truth.
3. **Encrypt before anything leaves the trusted device.** Destinations store opaque ciphertext only.
4. **Nothing is "backed up" until it is verified.** Upload ≠ backed up. A file counts only after every chunk was read back and the whole file was decrypted and hash-checked end to end at that destination.
5. **Every step is durable and resumable.** Progress is committed per chunk; a crash loses at most the chunk in flight.
6. **Storage-provider independence.** The engine talks to one interface (`StorageProvider`); every destination is an adapter.
7. **One implementation of security-critical code.** Crypto, hashing, chunking, manifests and the job state machine live in the Rust core and are shared by Windows (C ABI) and mobile (UniFFI). Dart and C# never re-implement them.

## 2. Components

```
                ┌──────────────── Phase 4 ────────────────┐   ┌──────── Phase 2 ────────┐
                │ Flutter app (Riverpod, GoRouter, Drift) │   │ WPF UI (MVVM)           │
                │ PhotoKit (Swift) / MediaStore (Kotlin)  │   │   │ Named Pipe (ACL'd)  │
                └──────────────┬──────────────────────────┘   │ Windows Service         │
                               │ UniFFI                        └──────────┬──────────────┘
                               ▼                                          │ C ABI (tv-ffi)
   ┌─────────────────────────────────── Rust core (Phase 1) ─────────────▼──────────────────┐
   │ tv-engine   vault lifecycle · scanner · backup pipeline · restore orchestration · DR   │
   │ tv-restore  streaming verified restore, end-to-end verification                        │
   │ tv-queue    SQLite: migrations, catalog, durable job queue + state machine             │
   │ tv-manifest encrypted per-version manifest                                             │
   │ tv-chunker  chunk plan · streaming reader · encrypted chunk object format              │
   │ tv-crypto   AES-256-GCM · Argon2id · key wrapping · vault key header                   │
   │ tv-hasher   streaming SHA-256                                                          │
   │ tv-storage  StorageProvider trait · local FS adapter · fault-injection wrapper         │
   │ tv-core     ids · typed errors · protocol constants · crash checkpoints                │
   └───────────────────────────────┬─────────────────────────────────────────────────────────┘
                                   ▼ StorageProvider
        Local folder (P1) · External HDD (P1 basic, P2 volume-ID) · Telegram/TDLib (P3) · NAS SMB3 (P6)
```

Crate dependency graph (acyclic, lower layers know nothing about upper ones):

```
tv-core ← tv-hasher ← tv-crypto ← tv-chunker ← tv-manifest
   ↑          ↑           ↑            ↑            ↑
   └──────────┴── tv-storage   tv-queue ┘            │
                     ↑            ↑                  │
                     └── tv-restore ─────────────────┘
                              ↑
                          tv-engine ← tv-cli (Phase 1 front end)
                              ↑
                          tv-ffi (Phase 2/4, planned) ← tv-sync (Phase 5, planned)
```

`tv-sync` and `tv-ffi` are **defined but not created** in Phase 1 (no placeholder code). Their boundaries are in §6.

Deviation from the suggested crate list (ADR-0002): `tv-storage` (provider trait + adapters), and `tv-engine` (orchestration) were added, `tv-queue` also owns the SQLite catalog, and `tv-cli` is the Phase 1 front end.

## 3. Data model in one picture

```
Asset (a file identity: source path, name, media type)
  └─ AssetVersion (immutable content: sha256, size, chunk layout, wrapped DEK)
       ├─ dedup_of → another version with identical content (no extra storage)
       ├─ Chunk[i]  (offset, len, plaintext sha, ciphertext sha, nonce, tag)
       │    └─ BackupCopy per target (remote locator, verified/corrupt/missing)
       ├─ Manifest (encrypted; same bytes on every target)
       │    └─ ManifestCopy per target
       └─ BackupJob per target (state machine)  → Completed only after end-to-end verification
```

## 4. Backup flow (summary — full spec in BACKUP_PROTOCOL.md)

1. **Scan**: walk folder; unchanged (size, mtime) files skipped; changed files hashed (streaming SHA-256), re-stat'ed (still being written → skip this round); new content → new version with a fresh DEK; identical content anywhere → dedup version; jobs created for every enabled target.
2. **Run job**: health-check destination → `Uploading`: for each chunk without a verified copy: read → hash → encrypt (AES-256-GCM, bound to asset/version/index/length) → put → read back & hash-compare → commit (one SQLite transaction).
3. **Verify** (`Verifying`): download every chunk, check ciphertext hash, decrypt, check plaintext hash, chain into a whole-file SHA-256 and compare with the scanned hash. Bad copies are marked corrupt and re-uploaded (max 3 rounds).
4. **Manifest**: encrypted once, uploaded, read back, decrypted with the master key, then `Completed` in the same transaction that records the manifest copy.

## 5. Storage provider interface

Implemented in `tv-storage` (Rust, synchronous — see ADR-0004):

| Method | Purpose |
|---|---|
| `capabilities()` | max object size, preferred chunk size, atomic replace |
| `initialize(target, vault)` | bind destination to vault; refuse a foreign vault |
| `health_check()` | reachability + free space; **must not create anything** |
| `put_object(key, bytes)` | durable write; returns locator |
| `get_object(locator)` | read |
| `locate(key)` | find an object without the DB (disaster recovery) |
| `verify(locator, sha256, size)` | re-read & compare |
| `read_vault_header()` | wrapped master key + KDF params for recovery |
| `list_manifests()` | enumerate manifests for recovery |
| `delete_object(locator)` | exists for future safe-deletion policies; **never called in Phase 1** |

Logical keys: `VaultHeader`, `Chunk{version_id, index}`, `Manifest{version_id}`. Adapters map them to their own addressing (paths, Telegram message ids, SMB paths).

Chunk size: one chunk layout per version, valid for all enabled targets = min over targets of `effective_chunk_size(configured, max_object_size − 1 MiB margin − overhead)`.

## 6. Planned boundaries (not built yet)

* **tv-ffi** (Phase 2/4): stable `extern "C"` API for .NET (opaque handles, UTF-8, error codes = `ErrorCode::as_str`) and UniFFI bindings for Flutter. Exposes `Vault` operations; never exposes raw keys.
* **tv-sync** (Phase 5): device identities (Ed25519/X25519 via vetted crates), encrypted sync events with per-device monotonic sequence numbers, idempotent apply, tombstones. Uses `sync_events` / `sync_checkpoints` tables already in schema v1.
* **Windows** (Phase 2): `TeleVault.Service` (Worker Service hosting the Rust engine via tv-ffi) owns the database lock; `TeleVault.Desktop` (WPF) talks to it over an ACL-restricted Named Pipe with versioned request/response contracts (API_CONTRACTS.md). Master key cached with DPAPI (CurrentUser) so the service can run unattended after the user unlocks once.
* **Telegram** (Phase 3): TDLib adapter, see TELEGRAM_INTEGRATION.md.
* **NAS** (Phase 6): SMB 3 adapter, disabled until configured.

## 7. Concurrency model (Phase 1)

* One engine process per database, enforced with an exclusive lock file (`<db>.lock`).
* Other processes (future UI) may open the database to read status and to pause/resume/cancel jobs (`tv_engine::control`) — the engine re-reads job state before every chunk and stops cleanly.
* SQLite WAL + `synchronous=FULL` + `busy_timeout`.
* Jobs run sequentially in Phase 1. Parallel uploads per destination are a Phase 3 concern (Telegram rate limits) and will be added behind the same per-chunk commit protocol.

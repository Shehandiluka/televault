# TeleVault

Personal, encrypted, local-first backup for original photos, videos and documents — across iPhone, Android and Windows 11, to your own storage (PC folder, external HDD, Telegram private channel, future NAS).

> **Status: Phase 1 complete — local backup engine (Rust) with CLI.** No Windows UI, mobile app, Telegram or NAS yet. Nothing here is production-ready until the release gate in `docs/PHASE1_PLAN.md` passes.

## What works today (Phase 1)
* Incremental scan of a folder (new / changed / still-being-written / deleted files; file-level dedup by SHA-256).
* Byte-for-byte preservation: originals are only read; restored files are SHA-256 identical.
* Streaming chunking (default 8 MiB, configurable 64 KiB–256 MiB), per-chunk AES-256-GCM bound to file/version/position/length.
* Argon2id password → wrapped master key → per-version data keys. No plaintext key is stored anywhere.
* Encrypted manifests (destinations never see file names).
* Durable SQLite job queue; every state change transactional and audited; crash recovery on start.
* Resume after network/storage loss, pause, or **real process crash** without re-uploading verified chunks.
* Read-back verification of every write and end-to-end verification before a file is marked backed up.
* Local folder and external-drive folder destinations (unplugged drive ⇒ job waits, folder never recreated on C:).
* Verified, resumable, streaming restore that never overwrites existing files.
* Disaster recovery from a destination folder + password with no database.

## Build & run (Windows 11)
```powershell
powershell -ExecutionPolicy Bypass -File scripts\setup.ps1   # audit tools (installs nothing)
scripts\build.ps1                                            # needs Rust + MSVC Build Tools
$tv = "core\rust\target\release\televault.exe"
& $tv --db D:\TeleVault\tv.db init
& $tv --db D:\TeleVault\tv.db add-target --name PC --path D:\TeleVaultStore
& $tv --db D:\TeleVault\tv.db add-target --name HDD --path E:\TeleVaultStore --type external_hdd
& $tv --db D:\TeleVault\tv.db backup "$env:USERPROFILE\Pictures"
& $tv --db D:\TeleVault\tv.db status
& $tv --db D:\TeleVault\tv.db versions
& $tv --db D:\TeleVault\tv.db restore --version <VERSION-ID> --out D:\Restored
& $tv recover --target-path E:\TeleVaultStore --out D:\Recovered        # no database needed
```

## Tests
```powershell
scripts\test.ps1          # 73 unit/integration/process-crash tests
scripts\test.ps1 -Large   # + 100 MiB, 5,000-chunk, 2 GiB streaming tests (release)
scripts\test.ps1 -Huge    # + 10 GiB and 50 GiB (needs lots of free disk)
```
Last executed results (Linux x86-64, Rust 1.97, 2026-12-20): **73 passed, 0 failed**; large-file: 100 MiB, 312 MiB/5,000 chunks, 2 GiB, 10 GiB all passed with peak memory 15–24 MiB. 50 GiB: not executed (disk). Not yet executed on Windows.

## Repository map
| Path | Contents |
|---|---|
| `core/rust/crates/` | tv-core, tv-hasher, tv-crypto, tv-chunker, tv-manifest, tv-storage, tv-queue, tv-restore, tv-engine, tv-cli |
| `database/migrations/` | schema v1 up/down |
| `docs/` | architecture, protocols, security & threat model, schema, contracts, recovery guide, ADRs, environment audit, Phase 1 plan |
| `security/test-vectors/` | NIST AES-GCM and RFC 9106 Argon2id vectors |
| `scripts/` | setup / build / test / package |
| `apps/`, `integrations/`, `packages/`, `infrastructure/`, `tests/` | scaffolding for Phases 2–9 (README only, no placeholder code) |

## Important limitations
* **Forgotten password = data unrecoverable** (by design; Recovery Kit comes in Phase 7).
* The local SQLite database is not encrypted (holds names/paths of your own files, no keys) — ADR-0006.
* iOS background uploads can never be continuous; Telegram limits must be discovered at runtime; iOS builds need a Mac.

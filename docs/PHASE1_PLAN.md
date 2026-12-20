# Phase 1 — Plan and Status

Goal: a working, local-only backup engine with verified, resumable backup and restore.

| # | Deliverable | Status | Evidence |
|---|---|---|---|
| 1 | Rust workspace + crate boundaries | ✅ | `core/rust`, ADR-0002 |
| 2 | SQLite schema v1 + migrations + rollback | ✅ | `database/migrations`, tv-queue tests |
| 3 | File scanner (new / changed / unstable / missing / dedup) | ✅ | engine tests |
| 4 | Streaming SHA-256 | ✅ | NIST vectors |
| 5 | AES-256-GCM + Argon2id + key wrapping | ✅ | NIST GCM + RFC 9106 vectors |
| 6 | Streaming chunker + per-chunk authenticated encryption | ✅ | boundary, tamper, reorder tests |
| 7 | Durable job queue + transactional state machine | ✅ | transition tests, job_events |
| 8 | Encrypted manifests | ✅ | tamper tests |
| 9 | Streaming, resumable, verified restore | ✅ | restore + crash-resume tests |
| 10 | Resume after interruption (in-process + real process abort) | ✅ | engine + tv-cli process tests |
| 11 | Local PC folder + external-drive folder targets | ✅ (basic) | disconnect/reconnect, two-target tests |
| 12 | Large-file streaming proof | ✅ 100 MiB, 312 MiB/5,000 chunks, 2 GiB, 10 GiB (see README) | `large_files.rs` |
| 13 | Disaster recovery without DB | ✅ | engine + CLI tests |

## Remaining / deferred from Phase 1
* 50 GiB end-to-end test: written, **not executed** (needs ~100 GB free disk). Chunk arithmetic for 50 GiB and 2 TiB is unit-tested.
* External HDD *volume-ID* identification (drive letter changes) — Phase 2 (Windows API). Phase 1 detects absence via the target marker file and never recreates the folder.
* Local disk-full during **restore** is pre-checked (`LOCAL_DISK_FULL`) but not exercised by an automated test.
* Running the test-suite natively on Windows 11 (code is portable; Windows-specific error codes for disk-full are mapped but untested on Windows).
* Parallel uploads; rate limiting (Phase 3).

## Release gate (applies from Phase 2 on; must be green before calling anything production-ready)
1. `scripts/test.ps1` all green on Windows 11, including `--features fault-injection` process tests.
2. Large-file suite: 2 GiB and 10 GiB on Windows NTFS and on an exFAT external drive.
3. Known-answer vectors pass; nonce-uniqueness test passes.
4. `cargo audit` clean; `cargo clippy -- -D warnings` clean.
5. Recovery Kit procedure executed by a human on a clean machine (Phase 7).

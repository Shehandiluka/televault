# Phase 1 Test Results (executed 2026-12-20, Linux x86-64, Rust 1.97.0)

| Suite | Command | Result |
|---|---|---|
| Unit + integration | `cargo test --workspace` | 67 passed, 0 failed, 5 ignored (large) |
| Process-crash (real abort) | `cargo test -p tv-cli --features fault-injection` | 6 passed, 0 failed |
| Clippy | `cargo clippy --workspace --all-targets --features tv-cli/fault-injection` | 0 warnings |

Large files (`--release`, sparse sources, full backup → end-to-end verify → restore → SHA-256 compare):

| Test | Size | Chunk | Chunks | Backup+verify | Restore+verify | Peak RSS |
|---|---|---|---|---|---|---|
| large_100mb | 100 MiB | 8 MiB | 13 | 0.9 s | 0.4 s | 22 MiB |
| many_chunks_small_chunk_size | 312 MiB | 64 KiB | 5,000 | 16.7 s | 4.1 s | 15 MiB |
| large_2gb | 2 GiB + 12,345 B | 8 MiB | 257 | 18.1 s | 9.1 s | 22 MiB |
| large_10gb | 10 GiB | 8 MiB | 1,280 | 93.0 s | 48.9 s | 24 MiB |
| large_50gb | 50 GiB | 64 MiB | 800 | **not executed** (needs ~110 GB free disk) | | |

The 10 GiB run used the code before two non-functional lint edits (type alias, `inspect_err`); all other rows ran on the final code.
Not executed anywhere yet: the suite on Windows 11 / NTFS / exFAT.
Raw log: `TEST_RESULTS_PHASE1_raw.log`.

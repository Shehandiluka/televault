# ADR-0005: Cryptography and storage dependency versions
Status: Accepted (Phase 1)

**Decision.** Use the long-established stable APIs: `aes-gcm 0.10.3`, `argon2 0.5.3`, `sha2 0.10.9`, `rand_core 0.6.4` (OsRng), `zeroize 1.9`, `rusqlite 0.32.1` with bundled SQLite (`libsqlite3-sys 0.30.1`), versions pinned by `Cargo.lock`. Newer major lines exist (e.g. `aes-gcm 0.11`, `argon2 0.6`, `rusqlite 0.44`); migrating is a deliberate, test-vector-gated task, not an incidental bump.
**Why bundled SQLite.** Identical SQLite on Windows, Android, iOS; no reliance on system versions.
**Consequences.** `cargo audit` + upgrade review is part of the Phase 9 release gate.

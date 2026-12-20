# ADR-0002: Crate boundaries
Status: Accepted (Phase 1)

**Decision.** Phase 1 crates: `tv-core, tv-hasher, tv-crypto, tv-chunker, tv-manifest, tv-storage, tv-queue, tv-restore, tv-engine, tv-cli`.
Differences from the suggested list:
* **Added `tv-storage`** — the provider trait must not live inside the engine (dependency inversion; adapters will be separate crates/projects).
* **Added `tv-engine`** — orchestration (scan → jobs → upload → verify → manifest) needs a home above queue/restore/storage.
* **`tv-queue` owns the SQLite catalog** as well as the job queue, because job transitions and chunk commits must share transactions.
* **Added `tv-cli`** as the Phase 1 front end (proves the engine works before any UI).
* **`tv-sync`, `tv-ffi` deferred** — not created as empty crates (no placeholder code); boundaries documented in ARCHITECTURE §6.

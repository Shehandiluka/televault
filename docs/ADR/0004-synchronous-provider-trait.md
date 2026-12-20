# ADR-0004: Synchronous StorageProvider in Phase 1
Status: Accepted (Phase 1), revisit in Phase 3

**Context.** The suggested interface used `async fn`. Phase 1 adapters are filesystem-only, and the job pipeline commits strictly per chunk.
**Decision.** Keep the trait synchronous; run the engine on a dedicated worker thread. Network adapters (TDLib, SMB) own their internal event loop and block the calling worker until the operation is durable.
**Consequences.** No async runtime in the core; simpler crash reasoning. If Phase 3 needs parallel uploads, the engine will run N workers over disjoint chunk ranges, each still committing per chunk; or the trait gains an async twin. Either change is additive.

# ADR-0003: Storage provider abstraction and logical object keys
Status: Accepted (Phase 1)

**Decision.** The engine addresses objects by logical key (`VaultHeader`, `Chunk{version,index}`, `Manifest{version}`); each adapter maps keys to its own locator and returns it for persistence. Adapters must support `locate(key)` so disaster recovery works without the database (local: computed path; Telegram: caption search; SMB: path). `health_check` must never create anything (an unplugged drive must not turn into an empty folder on C:). Every adapter write is followed by an engine-side read-back verification.
**Consequences.** Telegram's non-deterministic message ids are handled by storing locators per copy and by the opaque caption tag for recovery.

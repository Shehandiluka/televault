# ADR-0006: Local database is not encrypted in Phase 1
Status: Accepted with follow-up (Phase 7)

**Context.** The DB stores names, paths and plaintext hashes of files that already exist in plaintext on the same device; it stores only *wrapped* keys.
**Decision.** Plain SQLite in Phase 1; rely on OS account protection / BitLocker. Never copy the DB to any destination.
**Follow-up.** Phase 7 evaluates SQLCipher or column-level encryption, especially for mobile and for the "restore-only" devices of Phase 5 that do not hold the originals.

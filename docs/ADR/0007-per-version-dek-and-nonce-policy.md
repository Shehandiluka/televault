# ADR-0007: Per-version DEK, random nonces, deterministic re-seal for extra copies
Status: Accepted (Phase 1)

**Decision.** Each file version gets a random DEK (wrapped by MK). Chunks use random 96-bit nonces (DB-enforced unique per version). To place a chunk on another destination (or repair a damaged copy) without storing ciphertext locally, the engine re-encrypts with the *stored* nonce only after verifying the plaintext SHA-256 equals the stored one, and checks the result is byte-identical to the stored ciphertext hash.
**Consequences.** All destinations hold identical objects; a single manifest serves every destination; no plaintext is ever encrypted under a reused nonce. Cross-file chunk-level dedup is impossible (different DEKs) — file-level dedup by SHA-256 is implemented instead.

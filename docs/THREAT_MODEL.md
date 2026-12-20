# Threat Model

Assets: original files; backups; keys/password; metadata (names, dates, locations in EXIF are *inside* encrypted content).
Trust boundary: the user's own unlocked device is trusted. Every destination is untrusted.

| Threat | Mitigation | Phase / status |
|---|---|---|
| **Stolen phone** | OS lock + Keychain/Keystore-protected MK; remote revocation of device | P4/P5 (design) |
| **Stolen PC** | No plaintext keys at rest; DPAPI-bound cache; DB holds no keys. BitLocker recommended for originals + DB (metadata) | P1 no keys at rest ✅; DPAPI P2 |
| **Unauthorized paired device** | QR pairing with short-lived token + authenticated key exchange + explicit approval; per-device keys; revocation; restore requires authorization | P5 (design) |
| **Compromised Telegram account** | Attacker gets only ciphertext + sizes; cannot read names/content; cannot forge chunks (AEAD); deletion is detected by verification audits and covered by other destinations | P1 crypto ✅; P3 adapter |
| **Malicious / faulty storage provider** | Read-back verification after every write; end-to-end verification before `Completed`; restore checks ciphertext hash, AEAD tag and plaintext hash per chunk and whole-file SHA-256; refuses foreign-vault folders; path-traversal-safe locators | ✅ tested |
| **Corrupted files / bit rot** | As above; corrupt copies are marked and re-uploaded; restore never reports success on mismatch | ✅ tested |
| **Chunk reordering / substitution / truncation** | AAD binds asset, version, index, length | ✅ tested |
| **Manifest tampering** | AEAD over header (incl. wrapped DEK) + body; structure validation; unsafe names rejected | ✅ tested |
| **Accidental deletion (source)** | Source deletion only marks index missing; backups untouched; `delete_object` never called in P1 | ✅ tested |
| **Accidental deletion (destination)** | Multiple destinations; verification audit (P7) detects missing objects | P1 multi-target ✅; audit P7 |
| **Database corruption / loss** | WAL + FULL sync; integrity_check; full recovery from any destination without DB | ✅ DR tested |
| **Crash / power loss** | Per-chunk transactional commit; atomic object writes; crash recovery on unlock | ✅ process-abort tests |
| **Replay of sync events** | Per-device monotonic sequence numbers, `UNIQUE(device_id, sequence_number)`, idempotent apply, signed+encrypted payloads | P5 (schema ready) |
| **Unauthorized restore** | Requires MK (password / device key); P5 adds device authorization state | P1 ✅ (password) |
| **Leaked logs / metadata** | Stable error codes, no names/keys/content in logs or audit; destinations see only sizes/counts/UUIDs | ✅ tested |
| **Weak password / offline guessing of vault.tvk** | Argon2id 64 MiB/3/4; min length 8; param-downgrade rejected. Residual risk: a weak password is still guessable offline — Recovery Kit + strength meter in P7/P8 | partial |
| **Traffic analysis (sizes)** | Not mitigated in v1 (sizes ≈ original sizes). Optional padding buckets considered for P7 | accepted risk |
| **Nonce reuse** | Random 96-bit nonces, per-version DEK, DB unique constraint, deterministic re-seal only for hash-identical plaintext | ✅ tested |
| **Supply chain** | Pinned `Cargo.lock`; vetted crates only; `cargo audit` in release gate | P9 |

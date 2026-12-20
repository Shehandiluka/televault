# Security Model

## 1. Primitives (vetted RustCrypto crates only — no custom crypto)
| Purpose | Algorithm | Crate (locked version) |
|---|---|---|
| Authenticated encryption | AES-256-GCM, 96-bit nonce, 128-bit tag | `aes-gcm` 0.10.3 |
| Password KDF | Argon2id v1.3 | `argon2` 0.5.3 |
| Integrity | SHA-256 | `sha2` 0.10.9 |
| Randomness | OS CSPRNG (`getrandom`) | `rand_core` 0.6.4 `OsRng` |
| Key hygiene | zeroize on drop | `zeroize` 1.9 |

Known-answer tests: NIST GCM spec test cases 13/14/16 (cross-checked with OpenSSL) and RFC 9106 §5.3 Argon2id vector plus reference-implementation vectors (`security/test-vectors/`).

## 2. Key hierarchy
```
password ──Argon2id(salt 16 B, m=64 MiB, t=3, p=4)──► KEK            (never stored)
KEK ──AES-GCM wrap, AAD="…master-key-wrap/v1"|vault_id|key_version──► wrapped MK
MK (random 256-bit, per key_version) ──wrap, AAD="…dek-wrap/v1"|version_id|key_version──► wrapped DEK
DEK (random 256-bit, per file version) ──► chunks + manifest of that version
```
* Stored: salt, KDF params, wrapped MK (DB `key_metadata` + `vault` and `vault.tvk` on every target); wrapped DEK (DB + inside each manifest header). **No plaintext key is stored anywhere.**
* Contextual AAD prevents swapping wrapped keys between versions/vaults/key versions.
* KDF parameters are validated on unlock: an attacker who edits `vault.tvk` to weak parameters is rejected (OWASP floor m ≥ 19 MiB, t ≥ 2).
* `SecretKey` zeroizes on drop and redacts `Debug`. Passwords are read without echo or from stdin, never from argv, and held in `Zeroizing` buffers.

## 3. What is encrypted
* File contents: per chunk, AES-256-GCM with binding (CHUNKING_PROTOCOL §3).
* Manifests (file name, size, hashes, timestamps, chunk list): encrypted under the version DEK.
* Destinations see: object sizes and counts, the random version UUID in object names, key version. They never see names, paths, hashes of plaintext, or content.
* The **local database** is *not* encrypted in Phase 1: it contains file names, paths and plaintext hashes of the user's own files on the user's own device (the same device that holds the originals). It contains no keys. Phase 7 evaluates SQLCipher or encrypting sensitive columns (ADR-0006).

## 4. Key storage per platform (Phases 2–4)
* Windows: MK cached with DPAPI (CurrentUser scope) so the service runs unattended; ACL'd named pipe.
* Android: MK wrapped by an Android Keystore AES key (StrongBox where available).
* iOS: MK in Keychain, `kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly` (allows background tasks after first unlock).
Phase 1 (CLI) asks for the password per command; nothing is cached.

## 5. Recovery
Data is recoverable from any single destination + the password (tested: DB deleted → `recover`). Phase 7 adds a Recovery Kit: a random 256-bit recovery key (printed/QR) that wraps the MK a second time, so a forgotten password is survivable. **If both password and recovery key are lost, the data is unrecoverable by design.**

## 6. Logging
Errors carry stable codes; messages never include keys, passwords or file contents. The audit log stores event types and counts only, never file names (tested).

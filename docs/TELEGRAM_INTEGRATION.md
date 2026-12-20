# Telegram Integration (Phase 3 — design, not implemented)

> Nothing in this document is implemented yet. Limits and API behaviour MUST be re-verified against the official documentation (https://core.telegram.org/tdlib/docs/, https://core.telegram.org/api/files) at the start of Phase 3.

## Approach
* **TDLib** (official, user-account MTProto client) via its JSON interface (`td_json_client`) driven from Rust, or the .NET binding on Windows. Never the Bot API for storage (different, smaller limits) and never unofficial scraping.
* Authentication through TDLib's documented authorization states (phone → code → optional 2FA password). The 2FA password is entered by the user in the UI and never stored by TeleVault.
* Destination: a **private channel owned by the user**, created or selected explicitly. Channel ID stored in `storage_targets.config_json`; TDLib session files stored in the app data folder with OS protection (TDLib database encryption key held in DPAPI/Keystore/Keychain).

## Object mapping
* Each encrypted chunk/manifest is sent as a document (`inputMessageDocument` with `inputFileLocal`) from a temporary file containing only ciphertext.
* Caption: an opaque tag `tv1:<hex(sha256(vault_id|object key))[..32]>` — no names, no hashes of plaintext. Enables `locate()` through chat search for DB-less recovery.
* Locator persisted per copy: `{chat_id, message_id, remote unique file id}`. `file_id` alone is not treated as a durable guarantee: verification downloads the object and compares SHA-256.
* `vault.tvk` stored as a pinned document.

## Limits, errors, rate control
* Max object size **queried/configured at runtime**, never hardcoded; chunk size = min(configured, limit − safety margin) via `effective_chunk_size`.
* FloodWait / rate-limit errors ⇒ `STORAGE_RATE_LIMITED` with the server-provided wait, job → `WaitingForStorage`; bounded concurrency (start at 1–2 parallel uploads).
* Error classification maps TDLib errors to `StorageErrorKind` (Unavailable / RateLimited / TooLarge / NotFound / Other).
* Respect Telegram ToS: a private personal archive, normal client behaviour, no abuse of limits.

## Guarantees
* Telegram disconnected ⇒ local backups continue (other targets unaffected).
* Remote objects are never deleted because a local file was deleted.
* If Telegram rejects an object, the job fails/waits for that target only; other targets still satisfy policy; the dashboard never claims Telegram has a copy it does not.

# Telegram Integration (Phase 3 — implemented for iPhone, Dec 2026)

## Library
* **Official TDLib** (https://github.com/tdlib/td), pinned commit `ba53e6ae` (TDLib 1.8.72), built from source in CI together with OpenSSL 3.0 LTS (`scripts/build-ios-tdlib.sh`), linked statically into the iPhone app.
* Accessed only through TDLib's JSON interface (`td_create_client_id / td_send / td_receive / td_execute`) from the Rust crate `tv-telegram`. No Bot API, no unofficial endpoints.
* Telegram **api_id / api_hash** (my.telegram.org) identify the app build. Injected at build time from GitHub secrets `TG_API_ID`, `TG_API_HASH`; if absent, the app asks for them once.

## Sign-in
TDLib authorization states are surfaced 1:1: phone number → code (Telegram app / SMS) → two-step password (if set) → email address / email code (if Telegram requires it). The 2-step password is passed to TDLib and never stored by TeleVault. TDLib's local session database is encrypted with a random 32-byte key kept in the iOS Keychain (`AfterFirstUnlockThisDeviceOnly`).

## Storage model
* Destination = a **private channel** created by the app (`TeleVault Backup`), stored as `storage_targets.config_json = {"chat_id": …}`.
* Each encrypted object is one document message, uploaded from a temp file named with random hex.
* Caption = fixed words + opaque tag: `tvbackup tvchunk t<24 hex>`, `tvbackup tvmanifest t<24 hex>`, `tvbackup tvvault`. Tag = SHA-256(vault_id ‖ object key)[..12 bytes]. No names, sizes of originals, or plaintext hashes.
* Locator per copy: `{"c": chat_id, "m": message_id, "u": remote unique file id, "s": size}`.
* Upload is complete only after `updateMessageSendSucceeded` (server-confirmed message id). Failures (`updateMessageSendFailed`) are mapped to typed errors; 429/FLOOD_WAIT → `STORAGE_RATE_LIMITED` (job waits); TDLib itself also retries flood waits.

## Verification
* Per object after upload: message exists, document size equals the object size, upload completed.
* Before a job is `Completed`: the engine's end-to-end step **downloads every chunk back from Telegram**, checks ciphertext SHA-256, decrypts with AEAD binding, checks plaintext SHA-256 and the whole-file SHA-256; the manifest is downloaded and decrypted too. A `file_id` is never treated as proof.

## Recovery & other devices
* `tg_join_vault`: a new phone signs in, finds channels containing `tvbackup tvvault` (`searchMessages`), downloads the vault header, unlocks it with the vault password, then imports the catalog by downloading and decrypting every manifest (`tvmanifest` search). Everything is then restorable.
* `locate(key)` uses `searchChatMessages(tag)`, so chunks are found even without the database.

## Limits and honest caveats
* Object size cap configured at 1.5 GiB (below Telegram's 2 GB user limit); TeleVault chunks are 8 MiB, so the cap is never reached.
* Upload/download speed and limits are decided by Telegram; very large first backups take time.
* iOS background limits apply: keep the app open during big uploads; jobs resume from the last verified chunk.
* Superseded duplicate messages (re-uploads after a crash) are left in the channel (wasted space only); cleanup belongs to the safe-deletion policies of Phase 7.
* Deleting messages in the channel destroys those backups — the channel description warns about this.
* Windows (Phase 2) will use the same `tv-telegram` crate with a Windows TDLib build.

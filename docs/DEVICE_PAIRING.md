# Device Pairing (Phase 5 — design, not implemented)

1. New device D generates an identity key pair (Ed25519 for signatures, X25519 for key agreement — vetted crates, e.g. `ed25519-dalek`, `x25519-dalek`).
2. Authorized device A shows a QR code: `{vault_id, A's public key fingerprint, one-time pairing token (128-bit random, 5-minute expiry), A's local address}`. No long-lived secrets in the QR.
3. D scans it, connects to A on the LAN, both run an authenticated key exchange keyed by the token (PAKE-style, e.g. SPAKE2 via a vetted crate), deriving a session key.
4. Both display a 6-digit short authentication string; the user confirms they match.
5. A sends the MK wrapped to D's X25519 key over the session; D stores it in Keychain/Keystore/DPAPI.
6. A appends a signed `device_authorized` event (D's public keys, platform, name) to the encrypted device manifest.
7. Revocation: signed `device_revoked` event; Phase 7 key rotation re-wraps MK under a new key version so a revoked device cannot read *new* backups (it may retain what it already restored).

Sync events: encrypted under MK, signed by the device key, `(device_id, sequence_number)` unique and monotonic, applied idempotently, `sync_checkpoints` track the last applied sequence per device; deletions are tombstones that never remove remote backups automatically.

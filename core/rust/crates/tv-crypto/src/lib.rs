//! TeleVault cryptography.
//!
//! * AES-256-GCM (RustCrypto `aes-gcm`) for all authenticated encryption.
//! * Argon2id (RustCrypto `argon2`) for password-based key derivation.
//! * Nonces: 96-bit values from the OS CSPRNG. Every key in TeleVault
//!   encrypts at most a few million messages, far below the 2^32 bound that
//!   NIST SP 800-38D §8.3 sets for random nonces.
//! * Key material lives in [`SecretKey`], which zeroizes on drop and never
//!   implements `Debug`/`Display` with its bytes.
//!
//! No custom cryptographic algorithms are implemented here; this crate only
//! composes vetted primitives.

mod aead;
mod kdf;
pub mod keyring;
mod keys;

pub use aead::{decrypt_detached, encrypt_detached, random_nonce, Nonce96, Tag128};
pub use kdf::{derive_key_argon2id, KdfParams};
pub use keys::{unwrap_key, wrap_key, SecretKey, WrappedKey, WRAPPED_KEY_LEN};

/// Fill a buffer from the operating system CSPRNG.
pub fn random_bytes(buf: &mut [u8]) -> tv_core::Result<()> {
    use rand_core::RngCore;
    rand_core::OsRng
        .try_fill_bytes(buf)
        .map_err(|e| tv_core::Error::Crypto(format!("OS random generator failed: {e}")))
}

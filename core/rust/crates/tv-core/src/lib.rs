//! TeleVault core: shared identifiers, protocol constants and typed errors.
//!
//! Nothing in this crate performs I/O or cryptography. Every other crate
//! depends on it, so it must stay small and stable.

pub mod error;
pub mod fault;
pub mod ids;
pub mod protocol;
pub mod time;

pub use error::{Error, ErrorCode, Result, StorageErrorKind};
pub use ids::{AssetId, ChunkId, JobId, TargetId, VaultId, VersionId};

/// A SHA-256 digest.
pub type Hash32 = [u8; 32];

/// Hex-encode a digest (lowercase).
pub fn hex32(h: &Hash32) -> String {
    hex::encode(h)
}

/// Parse a lowercase/uppercase hex SHA-256 digest.
pub fn parse_hex32(s: &str) -> Result<Hash32> {
    let v = hex::decode(s).map_err(|_| Error::Corrupt(format!("invalid hex digest: {s}")))?;
    v.try_into()
        .map_err(|_| Error::Corrupt("digest is not 32 bytes".into()))
}

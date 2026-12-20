//! Protocol constants. Changing any of these is a protocol version change.

/// Version of the chunk/manifest wire format.
pub const PROTOCOL_VERSION: u16 = 1;

/// Magic bytes at the start of every encrypted chunk object.
pub const CHUNK_MAGIC: &[u8; 4] = b"TVC1";
/// Magic bytes at the start of every encrypted manifest object.
pub const MANIFEST_MAGIC: &[u8; 4] = b"TVM1";

/// Domain-separation labels used as the first bytes of AEAD associated data.
pub const AAD_LABEL_CHUNK: &[u8] = b"televault/chunk/v1";
pub const AAD_LABEL_MANIFEST: &[u8] = b"televault/manifest/v1";
pub const AAD_LABEL_DEK_WRAP: &[u8] = b"televault/dek-wrap/v1";
pub const AAD_LABEL_MK_WRAP: &[u8] = b"televault/master-key-wrap/v1";

/// AES-256-GCM sizes.
pub const KEY_LEN: usize = 32;
pub const NONCE_LEN: usize = 12;
pub const TAG_LEN: usize = 16;

/// Recommended default logical chunk size (8 MiB). Configurable per target.
pub const DEFAULT_CHUNK_SIZE: u64 = 8 * 1024 * 1024;
/// Smallest chunk size we allow (64 KiB) — keeps chunk-record counts sane.
pub const MIN_CHUNK_SIZE: u64 = 64 * 1024;
/// Largest chunk size we allow in memory per chunk (256 MiB).
pub const MAX_CHUNK_SIZE: u64 = 256 * 1024 * 1024;

/// Bytes added to a chunk by the object format: header + GCM tag.
/// Header = magic(4) + protocol(2) + key_version(4) + nonce(12).
pub const CHUNK_HEADER_LEN: usize = 4 + 2 + 4 + NONCE_LEN;
pub const CHUNK_OVERHEAD: u64 = (CHUNK_HEADER_LEN + TAG_LEN) as u64;

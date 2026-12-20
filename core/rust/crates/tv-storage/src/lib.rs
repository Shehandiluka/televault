//! Storage provider abstraction (docs/ARCHITECTURE.md §5, ADR-0003).
//!
//! The backup engine only talks to [`StorageProvider`]. Every destination —
//! local folder, external HDD, Telegram, NAS — is an adapter. Providers store
//! opaque *encrypted* objects; they never see keys or plaintext.
//!
//! The interface is synchronous in Phase 1 (ADR-0004): the engine runs on a
//! worker thread and network adapters (Telegram/TDLib, SMB) will own their own
//! event loops internally and block the calling worker.

pub mod local;
pub mod testing;

use serde::{Deserialize, Serialize};
use tv_core::{Hash32, Result, TargetId, VaultId, VersionId};

pub use local::LocalFsProvider;

/// Logical identity of an object. Adapters map it to their own addressing.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum ObjectKey {
    VaultHeader,
    Chunk { version_id: VersionId, index: u64 },
    Manifest { version_id: VersionId },
}

/// Adapter-specific locator persisted in `backup_copies.remote_locator`.
/// For the local adapter: a relative path. For Telegram (Phase 3): chat id +
/// message id + file unique id, serialized.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct RemoteLocator(pub String);

#[derive(Clone, Debug)]
pub struct RemoteObject {
    pub locator: RemoteLocator,
    pub size: u64,
    pub sha256: Hash32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VerificationResult {
    Ok,
    Missing,
    SizeMismatch { actual: u64 },
    HashMismatch,
}

#[derive(Clone, Debug)]
pub struct StorageHealth {
    pub available: bool,
    pub free_bytes: Option<u64>,
    pub message: String,
}

#[derive(Clone, Copy, Debug)]
pub struct StorageCapabilities {
    /// Largest single object the destination accepts (None = no known limit).
    pub max_object_size: Option<u64>,
    /// Chunk size this destination prefers.
    pub preferred_chunk_size: u64,
    /// Whether put_object atomically replaces an existing object with the same key.
    pub atomic_replace: bool,
}

pub trait StorageProvider: Send + Sync {
    /// Short adapter type name, e.g. "local", "telegram", "smb".
    fn kind(&self) -> &'static str;

    fn capabilities(&self) -> StorageCapabilities;

    /// Prepare the destination and bind it to this target + vault. Must refuse
    /// a destination that belongs to a different vault.
    fn initialize(&self, target_id: &TargetId, vault_id: &VaultId) -> Result<()>;

    /// Cheap reachability/capacity check. Must NOT create anything: a missing
    /// external drive has to show up as unavailable, not as an empty folder.
    fn health_check(&self) -> Result<StorageHealth>;

    /// Store an object durably. Returns only after the bytes are persisted.
    fn put_object(&self, key: &ObjectKey, data: &[u8]) -> Result<RemoteObject>;

    fn get_object(&self, locator: &RemoteLocator) -> Result<Vec<u8>>;

    /// Find an object by its logical key without the local database (used by
    /// disaster recovery). Local adapters compute the path; remote adapters
    /// search their own index. Returns Ok(None) if absent.
    fn locate(&self, key: &ObjectKey) -> Result<Option<RemoteLocator>>;

    /// Re-read the object and compare size + SHA-256.
    fn verify(
        &self,
        locator: &RemoteLocator,
        expected_sha256: &Hash32,
        expected_size: u64,
    ) -> Result<VerificationResult>;

    /// Read the vault key header written at initialization (for recovery).
    fn read_vault_header(&self) -> Result<Vec<u8>>;

    /// Enumerate manifest objects (for disaster recovery without a database).
    fn list_manifests(&self) -> Result<Vec<RemoteLocator>>;

    /// Delete an object. The Phase 1 engine never calls this; deletion is
    /// governed by safe-deletion policies (Phase 7).
    fn delete_object(&self, locator: &RemoteLocator) -> Result<()>;
}

/// Effective chunk size for a destination: the configured size, reduced if the
/// destination's per-object limit (minus a 1 MiB safety margin and the object
/// overhead) is smaller.
pub fn effective_chunk_size(configured: u64, caps: &StorageCapabilities) -> u64 {
    match caps.max_object_size {
        Some(max) => {
            let margin = 1024 * 1024 + tv_core::protocol::CHUNK_OVERHEAD;
            configured
                .min(max.saturating_sub(margin))
                .max(tv_core::protocol::MIN_CHUNK_SIZE)
        }
        None => configured,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn chunk_size_respects_provider_limit() {
        let caps = StorageCapabilities {
            max_object_size: Some(4 * 1024 * 1024),
            preferred_chunk_size: 0,
            atomic_replace: true,
        };
        let cs = effective_chunk_size(8 * 1024 * 1024, &caps);
        assert!(cs + tv_core::protocol::CHUNK_OVERHEAD < 4 * 1024 * 1024);
        let caps = StorageCapabilities {
            max_object_size: None,
            preferred_chunk_size: 0,
            atomic_replace: true,
        };
        assert_eq!(effective_chunk_size(8 << 20, &caps), 8 << 20);
    }
}

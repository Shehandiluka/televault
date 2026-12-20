//! Local filesystem adapter: a folder on the PC or on an external drive.
//!
//! Layout under the configured root:
//! ```text
//! televault-target.json          marker: target id + vault id (no secrets)
//! vault.tvk                      vault key header (wrapped master key)
//! objects/chunks/<vv>/<version>/<index>.tvc
//! objects/manifests/<version>.tvm
//! ```
//! Writes go to a temp file, are fsynced, then atomically renamed.
//! If the root or marker is missing (drive unplugged, wrong drive letter) the
//! adapter reports `Unavailable` and never recreates the folder outside
//! `initialize`, so backups can't silently land on the system disk.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};
use tv_core::{Error, Hash32, Result, StorageErrorKind as K, TargetId, VaultId};

use crate::*;

const MARKER: &str = "televault-target.json";
const VAULT_HEADER: &str = "vault.tvk";
/// Keep this much free space on the destination as a safety reserve.
pub const FREE_SPACE_RESERVE: u64 = 64 * 1024 * 1024;

#[derive(Serialize, Deserialize, Debug)]
struct Marker {
    format: u16,
    target_id: TargetId,
    vault_id: VaultId,
}

pub struct LocalFsProvider {
    root: PathBuf,
    chunk_size: u64,
}

impl LocalFsProvider {
    pub fn new(root: impl Into<PathBuf>, chunk_size: u64) -> Self {
        Self {
            root: root.into(),
            chunk_size,
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn rel_path(key: &ObjectKey) -> String {
        match key {
            ObjectKey::VaultHeader => VAULT_HEADER.to_string(),
            ObjectKey::Chunk { version_id, index } => {
                let v = version_id.to_string();
                format!("objects/chunks/{}/{}/{:010}.tvc", &v[..2], v, index)
            }
            ObjectKey::Manifest { version_id } => format!("objects/manifests/{version_id}.tvm"),
        }
    }

    /// Resolve a locator, refusing absolute paths and `..` (a tampered
    /// database must not be able to read arbitrary files).
    fn resolve(&self, loc: &RemoteLocator) -> Result<PathBuf> {
        let p = Path::new(&loc.0);
        if p.is_absolute() || !p.components().all(|c| matches!(c, Component::Normal(_))) {
            return Err(Error::InvalidInput("invalid local locator".into()));
        }
        Ok(self.root.join(p))
    }

    fn read_marker(&self) -> Result<Marker> {
        let bytes = fs::read(self.root.join(MARKER)).map_err(|e| {
            if e.kind() == io::ErrorKind::NotFound {
                Error::storage(
                    K::Unavailable,
                    format!(
                        "destination not present or not initialized: {}",
                        self.root.display()
                    ),
                )
            } else {
                map_io(e)
            }
        })?;
        serde_json::from_slice(&bytes)
            .map_err(|_| Error::storage(K::Corrupt, "target marker unreadable"))
    }

    fn ensure_present(&self) -> Result<()> {
        self.read_marker().map(|_| ())
    }

    fn free_bytes(&self) -> Option<u64> {
        fs2::available_space(&self.root).ok()
    }

    fn write_atomic(&self, rel: &str, data: &[u8]) -> Result<PathBuf> {
        let final_path = self.root.join(rel);
        let dir = final_path.parent().expect("object path has parent");
        fs::create_dir_all(dir).map_err(map_io)?;
        let mut rnd = [0u8; 8];
        tv_crypto::random_bytes(&mut rnd)?;
        let tmp = dir.join(format!(
            ".{}.tmp-{}",
            final_path.file_name().unwrap().to_string_lossy(),
            hex::encode(rnd)
        ));
        let res = (|| -> io::Result<()> {
            let mut f = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
            f.write_all(data)?;
            f.sync_all()?;
            drop(f);
            fs::rename(&tmp, &final_path)?;
            sync_dir(dir)?;
            Ok(())
        })();
        if let Err(e) = res {
            let _ = fs::remove_file(&tmp);
            return Err(map_io(e));
        }
        Ok(final_path)
    }
}

fn sync_dir(dir: &Path) -> io::Result<()> {
    // Best effort: some filesystems (SMB shares, exFAT drives on iOS) refuse
    // fsync on a directory. The file itself was fsynced and every object is
    // re-read and hash-verified by the engine, so this never decides success.
    #[cfg(unix)]
    {
        if let Ok(d) = File::open(dir) {
            let _ = d.sync_all();
        }
    }
    #[cfg(not(unix))]
    {
        let _ = dir; // NTFS: rename is journaled; directory handles cannot be fsynced portably.
    }
    Ok(())
}

fn map_io(e: io::Error) -> Error {
    let full = e.kind() == io::ErrorKind::StorageFull
        || cfg!(unix) && e.raw_os_error() == Some(28)
        || cfg!(windows) && matches!(e.raw_os_error(), Some(112) | Some(39));
    if full {
        return Error::storage(K::Full, "destination disk is full");
    }
    match e.kind() {
        io::ErrorKind::NotFound => Error::storage(K::NotFound, e.to_string()),
        io::ErrorKind::PermissionDenied => Error::storage(K::Other, e.to_string()),
        _ => Error::storage(K::Unavailable, e.to_string()),
    }
}

impl StorageProvider for LocalFsProvider {
    fn kind(&self) -> &'static str {
        "local"
    }

    fn capabilities(&self) -> StorageCapabilities {
        StorageCapabilities {
            max_object_size: None,
            preferred_chunk_size: self.chunk_size,
            atomic_replace: true,
        }
    }

    fn initialize(&self, target_id: &TargetId, vault_id: &VaultId) -> Result<()> {
        fs::create_dir_all(&self.root).map_err(map_io)?;
        match self.read_marker() {
            Ok(m) if m.vault_id != *vault_id => Err(Error::InvalidInput(
                "this folder already belongs to a different TeleVault vault".into(),
            )),
            Ok(_) => Ok(()),
            Err(Error::Storage {
                kind: K::Unavailable,
                ..
            }) => {
                let m = Marker {
                    format: 1,
                    target_id: *target_id,
                    vault_id: *vault_id,
                };
                self.write_atomic(MARKER, &serde_json::to_vec_pretty(&m).unwrap())?;
                Ok(())
            }
            Err(e) => Err(e),
        }
    }

    fn health_check(&self) -> Result<StorageHealth> {
        match self.read_marker() {
            Ok(_) => Ok(StorageHealth {
                available: true,
                free_bytes: self.free_bytes(),
                message: "ok".into(),
            }),
            Err(Error::Storage {
                kind: K::Unavailable,
                message,
            }) => Ok(StorageHealth {
                available: false,
                free_bytes: None,
                message,
            }),
            Err(e) => Err(e),
        }
    }

    fn put_object(&self, key: &ObjectKey, data: &[u8]) -> Result<RemoteObject> {
        self.ensure_present()?;
        if let Some(free) = self.free_bytes() {
            if free < data.len() as u64 + FREE_SPACE_RESERVE {
                return Err(Error::storage(
                    K::Full,
                    format!("only {free} bytes free at destination"),
                ));
            }
        }
        let rel = Self::rel_path(key);
        self.write_atomic(&rel, data)?;
        Ok(RemoteObject {
            locator: RemoteLocator(rel),
            size: data.len() as u64,
            sha256: tv_hasher::sha256(data),
        })
    }

    fn get_object(&self, locator: &RemoteLocator) -> Result<Vec<u8>> {
        self.ensure_present()?;
        let p = self.resolve(locator)?;
        let mut f = File::open(&p).map_err(map_io)?;
        let mut v = Vec::with_capacity(f.metadata().map(|m| m.len() as usize).unwrap_or(0));
        f.read_to_end(&mut v).map_err(map_io)?;
        Ok(v)
    }

    fn locate(&self, key: &ObjectKey) -> Result<Option<RemoteLocator>> {
        self.ensure_present()?;
        let rel = Self::rel_path(key);
        Ok(self.root.join(&rel).is_file().then_some(RemoteLocator(rel)))
    }

    fn verify(
        &self,
        locator: &RemoteLocator,
        expected: &Hash32,
        expected_size: u64,
    ) -> Result<VerificationResult> {
        self.ensure_present()?;
        let p = self.resolve(locator)?;
        let meta = match fs::metadata(&p) {
            Ok(m) => m,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                return Ok(VerificationResult::Missing)
            }
            Err(e) => return Err(map_io(e)),
        };
        if meta.len() != expected_size {
            return Ok(VerificationResult::SizeMismatch { actual: meta.len() });
        }
        let (h, _) = tv_hasher::sha256_file(&p)?;
        Ok(if &h == expected {
            VerificationResult::Ok
        } else {
            VerificationResult::HashMismatch
        })
    }

    fn read_vault_header(&self) -> Result<Vec<u8>> {
        self.get_object(&RemoteLocator(VAULT_HEADER.into()))
    }

    fn list_manifests(&self) -> Result<Vec<RemoteLocator>> {
        self.ensure_present()?;
        let dir = self.root.join("objects/manifests");
        let mut out = Vec::new();
        let rd = match fs::read_dir(&dir) {
            Ok(rd) => rd,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(out),
            Err(e) => return Err(map_io(e)),
        };
        for e in rd {
            let name = e.map_err(map_io)?.file_name().to_string_lossy().to_string();
            if name.ends_with(".tvm") && !name.starts_with('.') {
                out.push(RemoteLocator(format!("objects/manifests/{name}")));
            }
        }
        out.sort_by(|a, b| a.0.cmp(&b.0));
        Ok(out)
    }

    fn delete_object(&self, locator: &RemoteLocator) -> Result<()> {
        self.ensure_present()?;
        fs::remove_file(self.resolve(locator)?).map_err(map_io)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tv_core::VersionId;

    fn setup() -> (tempfile::TempDir, LocalFsProvider, VaultId) {
        let d = tempfile::tempdir().unwrap();
        let p = LocalFsProvider::new(d.path().join("store"), 1 << 20);
        let v = VaultId::new();
        p.initialize(&TargetId::new(), &v).unwrap();
        (d, p, v)
    }

    #[test]
    fn put_get_verify() {
        let (_d, p, _) = setup();
        let key = ObjectKey::Chunk {
            version_id: VersionId::new(),
            index: 7,
        };
        let o = p.put_object(&key, b"hello").unwrap();
        assert_eq!(p.get_object(&o.locator).unwrap(), b"hello");
        assert_eq!(
            p.verify(&o.locator, &o.sha256, 5).unwrap(),
            VerificationResult::Ok
        );
        assert_eq!(
            p.verify(&o.locator, &[0; 32], 5).unwrap(),
            VerificationResult::HashMismatch
        );
        assert_eq!(
            p.verify(&o.locator, &o.sha256, 6).unwrap(),
            VerificationResult::SizeMismatch { actual: 5 }
        );
        // overwrite is atomic replace
        let o2 = p.put_object(&key, b"world!").unwrap();
        assert_eq!(o2.locator, o.locator);
        assert_eq!(p.get_object(&o.locator).unwrap(), b"world!");
    }

    #[test]
    fn missing_object_reported() {
        let (_d, p, _) = setup();
        assert_eq!(
            p.verify(&RemoteLocator("objects/x.tvc".into()), &[0; 32], 1)
                .unwrap(),
            VerificationResult::Missing
        );
    }

    #[test]
    fn disconnected_drive_is_unavailable_and_not_recreated() {
        let (d, p, _) = setup();
        fs::remove_dir_all(d.path().join("store")).unwrap(); // "unplug"
        assert!(!p.health_check().unwrap().available);
        let err = p
            .put_object(
                &ObjectKey::Manifest {
                    version_id: VersionId::new(),
                },
                b"x",
            )
            .unwrap_err();
        assert_eq!(err.code(), tv_core::ErrorCode::StorageUnavailable);
        assert!(
            !d.path().join("store").exists(),
            "adapter must not recreate an unplugged destination"
        );
    }

    #[test]
    fn refuses_foreign_vault_and_path_traversal() {
        let (_d, p, _) = setup();
        assert!(p.initialize(&TargetId::new(), &VaultId::new()).is_err());
        assert!(p
            .get_object(&RemoteLocator("../../etc/passwd".into()))
            .is_err());
        assert!(p.get_object(&RemoteLocator("/etc/passwd".into())).is_err());
    }

    #[test]
    fn lists_manifests_only() {
        let (_d, p, _) = setup();
        p.put_object(
            &ObjectKey::Manifest {
                version_id: VersionId::new(),
            },
            b"m1",
        )
        .unwrap();
        p.put_object(
            &ObjectKey::Chunk {
                version_id: VersionId::new(),
                index: 0,
            },
            b"c",
        )
        .unwrap();
        assert_eq!(p.list_manifests().unwrap().len(), 1);
    }
}

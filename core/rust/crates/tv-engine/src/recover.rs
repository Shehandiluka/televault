//! Disaster recovery with NO database: only a storage target + password.
//! Proves the "PC died, phone lost, reinstall" path (docs/RECOVERY_GUIDE.md).

use std::path::{Path, PathBuf};

use tv_core::{Error, Result};
use tv_crypto::keyring::VaultKeyHeader;
use tv_manifest::open_manifest;
use tv_restore::{locate_by_key, restore_version, MemoryProgress, RestoreRequest};
use tv_storage::{LocalFsProvider, StorageProvider};

#[derive(Debug, Default)]
pub struct RecoveryReport {
    pub restored: Vec<PathBuf>,
    pub failed: Vec<(String, String)>,
}

pub fn recover_from_local_target(
    target_root: &Path,
    password: &[u8],
    out_dir: &Path,
    allow_weak_kdf: bool,
) -> Result<RecoveryReport> {
    let p = LocalFsProvider::new(target_root, tv_core::protocol::DEFAULT_CHUNK_SIZE);
    recover_from_provider(&p, password, out_dir, allow_weak_kdf)
}

pub fn recover_from_provider(
    p: &dyn StorageProvider,
    password: &[u8],
    out_dir: &Path,
    allow_weak_kdf: bool,
) -> Result<RecoveryReport> {
    let header = VaultKeyHeader::from_json(&p.read_vault_header()?)?;
    let mk = header.unlock(password, allow_weak_kdf)?;
    std::fs::create_dir_all(out_dir)?;
    let mut rep = RecoveryReport::default();
    for loc in p.list_manifests()? {
        let obj = match p.get_object(&loc) {
            Ok(o) => o,
            Err(e) => {
                rep.failed.push((loc.0.clone(), e.code().as_str().into()));
                continue;
            }
        };
        let m = match open_manifest(&obj, &mk) {
            Ok(o) => o.manifest,
            Err(e) => {
                rep.failed.push((loc.0.clone(), e.code().as_str().into()));
                continue;
            }
        };
        let locate = locate_by_key(p, &m);
        let never = || false;
        let temp = out_dir.join(format!(".televault-restore-{}.part", m.version_id));
        let req = RestoreRequest {
            storage: p,
            manifest_object: &obj,
            master_key: &mk,
            dest_dir: out_dir,
            temp_path: &temp,
            locate: &locate,
            should_stop: &never,
            file_name: None,
        };
        match restore_version(&req, &mut MemoryProgress::default()) {
            Ok(f) => rep.restored.push(f.path),
            Err(e) => {
                let _ = std::fs::remove_file(&temp);
                rep.failed.push((loc.0.clone(), e.code().as_str().into()))
            }
        }
    }
    if rep.restored.is_empty() && !rep.failed.is_empty() {
        return Err(Error::Integrity(format!(
            "{} manifests could not be restored",
            rep.failed.len()
        )));
    }
    Ok(rep)
}

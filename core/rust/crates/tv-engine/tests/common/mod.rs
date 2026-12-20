#![allow(dead_code)]
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use rand_core::{OsRng, RngCore};
use tv_core::{TargetId, VersionId};
use tv_crypto::KdfParams;
use tv_engine::Vault;
use tv_storage::testing::FaultyStorage;
use tv_storage::LocalFsProvider;

pub const PW: &[u8] = b"test password 123";
pub const KIB: u64 = 1024;

pub struct Env {
    pub dir: tempfile::TempDir,
    pub vault: Vault,
    pub target: TargetId,
    pub chunk: u64,
}

impl Env {
    pub fn db_path(&self) -> PathBuf {
        self.dir.path().join("tv.db")
    }
    pub fn src(&self) -> PathBuf {
        self.dir.path().join("src")
    }
    pub fn store(&self) -> PathBuf {
        self.dir.path().join("store")
    }
    pub fn out(&self) -> PathBuf {
        self.dir.path().join("out")
    }
    /// Swap in a fault-injecting provider for the target.
    pub fn faulty(&mut self) -> Arc<FaultyStorage<LocalFsProvider>> {
        let f = Arc::new(FaultyStorage::new(LocalFsProvider::new(
            self.store(),
            self.chunk,
        )));
        self.vault.attach_provider(self.target, f.clone());
        f
    }
    pub fn reopen(self) -> Env {
        let Env {
            dir,
            vault,
            target,
            chunk,
        } = self;
        drop(vault);
        let vault = Vault::unlock(&dir.path().join("tv.db"), PW, true).unwrap();
        Env {
            dir,
            vault,
            target,
            chunk,
        }
    }
    pub fn version_of(&self, name: &str) -> VersionId {
        let db = self.vault.db();
        let mut found = None;
        for v in db.versions().unwrap() {
            if db.asset(&v.asset_id).unwrap().original_name == name {
                found = Some(v.id); // latest wins
            }
        }
        found.unwrap_or_else(|| panic!("no version for {name}"))
    }
}

pub fn setup(chunk: u64) -> Env {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join("src")).unwrap();
    let mut vault = Vault::init(
        &dir.path().join("tv.db"),
        PW,
        KdfParams::INSECURE_TEST_ONLY,
        true,
    )
    .unwrap();
    let target = vault
        .add_local_target("pc", &dir.path().join("store"), "local", chunk)
        .unwrap();
    Env {
        dir,
        vault,
        target,
        chunk,
    }
}

pub fn random_bytes(n: usize) -> Vec<u8> {
    let mut v = vec![0u8; n];
    OsRng.fill_bytes(&mut v);
    v
}

pub fn write(path: &Path, data: &[u8]) {
    if let Some(p) = path.parent() {
        fs::create_dir_all(p).unwrap();
    }
    fs::write(path, data).unwrap();
}

pub fn sha(path: &Path) -> String {
    tv_core::hex32(&tv_hasher::sha256_file(path).unwrap().0)
}

/// All files under the store (chunk + manifest objects).
pub fn files_under(root: &Path) -> Vec<PathBuf> {
    walk(root)
}
fn walk(p: &Path) -> Vec<PathBuf> {
    let mut v = Vec::new();
    if let Ok(rd) = fs::read_dir(p) {
        for e in rd.flatten() {
            let path = e.path();
            if path.is_dir() {
                v.extend(walk(&path));
            } else {
                v.push(path);
            }
        }
    }
    v.sort();
    v
}

pub fn chunk_files(store: &Path) -> Vec<PathBuf> {
    files_under(&store.join("objects/chunks"))
}

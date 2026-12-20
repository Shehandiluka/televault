//! Fault-injecting wrapper used by tests to simulate network drops, storage
//! disconnection, disk-full and corruption deterministically. It contains no
//! production behaviour; it only wraps a real provider.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

use tv_core::{Error, Hash32, Result, StorageErrorKind as K, TargetId, VaultId};

use crate::*;

#[derive(Default)]
pub struct Faults {
    /// After this many successful chunk puts, every further put fails with `fail_kind`.
    pub fail_chunk_puts_after: Option<u64>,
    pub fail_kind: Option<K>,
    /// Corrupt (flip a byte of) the stored object for these chunk indices.
    pub corrupt_chunk_indices: Vec<u64>,
    /// Report unavailable from health checks.
    pub offline: bool,
    /// Corrupt the bytes returned by the next N get_object calls (bit rot / bad read).
    pub corrupt_next_gets: u64,
}

pub struct FaultyStorage<P: StorageProvider> {
    pub inner: P,
    pub faults: Mutex<Faults>,
    chunk_puts: AtomicU64,
    gets: AtomicU64,
}

impl<P: StorageProvider> FaultyStorage<P> {
    pub fn new(inner: P) -> Self {
        Self {
            inner,
            faults: Mutex::new(Faults::default()),
            chunk_puts: AtomicU64::new(0),
            gets: AtomicU64::new(0),
        }
    }
    pub fn chunk_puts(&self) -> u64 {
        self.chunk_puts.load(Ordering::SeqCst)
    }
    pub fn gets(&self) -> u64 {
        self.gets.load(Ordering::SeqCst)
    }
    pub fn set(&self, f: Faults) {
        *self.faults.lock().unwrap() = f;
    }
}

impl<P: StorageProvider> StorageProvider for FaultyStorage<P> {
    fn kind(&self) -> &'static str {
        self.inner.kind()
    }
    fn capabilities(&self) -> StorageCapabilities {
        self.inner.capabilities()
    }
    fn initialize(&self, t: &TargetId, v: &VaultId) -> Result<()> {
        self.inner.initialize(t, v)
    }
    fn health_check(&self) -> Result<StorageHealth> {
        if self.faults.lock().unwrap().offline {
            return Ok(StorageHealth {
                available: false,
                free_bytes: None,
                message: "simulated offline".into(),
            });
        }
        self.inner.health_check()
    }
    fn put_object(&self, key: &ObjectKey, data: &[u8]) -> Result<RemoteObject> {
        let f = self.faults.lock().unwrap();
        if f.offline {
            return Err(Error::storage(K::Unavailable, "simulated offline"));
        }
        if let ObjectKey::Chunk { index, .. } = key {
            if let Some(n) = f.fail_chunk_puts_after {
                if self.chunk_puts() >= n {
                    return Err(Error::storage(
                        f.fail_kind.unwrap_or(K::Unavailable),
                        "simulated failure",
                    ));
                }
            }
            let corrupt = f.corrupt_chunk_indices.contains(index);
            drop(f);
            let r = if corrupt {
                let mut bad = data.to_vec();
                let last = bad.len() - 1;
                bad[last] ^= 0xff;
                let mut o = self.inner.put_object(key, &bad)?;
                o.sha256 = tv_hasher::sha256(data); // lie, like a faulty disk would
                o
            } else {
                self.inner.put_object(key, data)?
            };
            self.chunk_puts.fetch_add(1, Ordering::SeqCst);
            return Ok(r);
        }
        drop(f);
        self.inner.put_object(key, data)
    }
    fn get_object(&self, l: &RemoteLocator) -> Result<Vec<u8>> {
        if self.faults.lock().unwrap().offline {
            return Err(Error::storage(K::Unavailable, "simulated offline"));
        }
        self.gets.fetch_add(1, Ordering::SeqCst);
        let mut data = self.inner.get_object(l)?;
        let mut f = self.faults.lock().unwrap();
        if f.corrupt_next_gets > 0 && !data.is_empty() {
            f.corrupt_next_gets -= 1;
            let mid = data.len() / 2;
            data[mid] ^= 0x01;
        }
        Ok(data)
    }
    fn locate(&self, k: &ObjectKey) -> Result<Option<RemoteLocator>> {
        self.inner.locate(k)
    }
    fn verify(&self, l: &RemoteLocator, h: &Hash32, s: u64) -> Result<VerificationResult> {
        self.inner.verify(l, h, s)
    }
    fn read_vault_header(&self) -> Result<Vec<u8>> {
        self.inner.read_vault_header()
    }
    fn list_manifests(&self) -> Result<Vec<RemoteLocator>> {
        self.inner.list_manifests()
    }
    fn delete_object(&self, l: &RemoteLocator) -> Result<()> {
        self.inner.delete_object(l)
    }
}

//! Streaming SHA-256. Files are hashed with a fixed-size buffer, so memory use
//! is constant regardless of file size.

use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{self, Read};
use std::path::Path;
use tv_core::{Hash32, Result};

/// Read buffer used for streaming hashes (1 MiB).
pub const HASH_BUF_LEN: usize = 1024 * 1024;

pub fn sha256(data: &[u8]) -> Hash32 {
    Sha256::digest(data).into()
}

/// Incremental hasher, re-exported so callers don't depend on `sha2` directly.
#[derive(Default, Clone)]
pub struct StreamHasher {
    inner: Sha256,
    bytes: u64,
}

impl StreamHasher {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn update(&mut self, data: &[u8]) {
        self.inner.update(data);
        self.bytes += data.len() as u64;
    }
    pub fn bytes(&self) -> u64 {
        self.bytes
    }
    pub fn finalize(self) -> Hash32 {
        self.inner.finalize().into()
    }
}

/// Hash everything a reader yields. Returns (digest, byte count).
pub fn sha256_reader<R: Read>(mut r: R) -> Result<(Hash32, u64)> {
    let mut h = StreamHasher::new();
    let mut buf = vec![0u8; HASH_BUF_LEN];
    loop {
        let n = match r.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e.into()),
        };
        h.update(&buf[..n]);
    }
    let bytes = h.bytes();
    Ok((h.finalize(), bytes))
}

/// Hash a file by streaming it. Returns (digest, size).
pub fn sha256_file(path: &Path) -> Result<(Hash32, u64)> {
    sha256_reader(File::open(path)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    // FIPS 180-2 / NIST CAVP known answers.
    #[test]
    fn known_answers() {
        assert_eq!(
            tv_core::hex32(&sha256(b"")),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            tv_core::hex32(&sha256(b"abc")),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            tv_core::hex32(&sha256(
                b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"
            )),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
    }

    #[test]
    fn one_million_a_streamed() {
        // NIST: SHA-256 of 1,000,000 x 'a'
        let data = vec![b'a'; 1_000_000];
        let (h, n) = sha256_reader(&data[..]).unwrap();
        assert_eq!(n, 1_000_000);
        assert_eq!(
            tv_core::hex32(&h),
            "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0"
        );
    }

    #[test]
    fn file_hash_matches_memory_hash_across_buffer_boundaries() {
        let mut f = tempfile::NamedTempFile::new().unwrap();
        let data: Vec<u8> = (0..(HASH_BUF_LEN * 2 + 17))
            .map(|i| (i * 31 % 251) as u8)
            .collect();
        f.write_all(&data).unwrap();
        let (h, n) = sha256_file(f.path()).unwrap();
        assert_eq!(n as usize, data.len());
        assert_eq!(h, sha256(&data));
    }
}

//! Version manifest (docs/BACKUP_PROTOCOL.md §4).
//!
//! The manifest lists every chunk of a file version with its hashes and
//! nonce, plus original name/size/hash. It is serialized to JSON *inside*
//! AES-256-GCM, so destinations never see filenames or hashes of content.
//!
//! Envelope:
//! ```text
//! header = "TVM1" | format u16 | key_version u32 | version_id[16] | wrapped_dek[60] | nonce[12]
//! object = header | ciphertext(JSON) | tag[16]
//! AAD    = "televault/manifest/v1" | header
//! ```
//! The DEK is wrapped under the master key with AAD bound to version_id and
//! key_version, so restore needs only the master key and this object.

use serde::{Deserialize, Serialize};
use tv_core::protocol::{AAD_LABEL_MANIFEST, MANIFEST_MAGIC, NONCE_LEN, PROTOCOL_VERSION, TAG_LEN};
use tv_core::{AssetId, Error, Hash32, Result, VaultId, VersionId};
use tv_crypto::keyring::unwrap_dek;
use tv_crypto::{
    decrypt_detached, encrypt_detached, random_nonce, SecretKey, WrappedKey, WRAPPED_KEY_LEN,
};

pub const MANIFEST_FORMAT: u16 = 1;
const HEADER_LEN: usize = 4 + 2 + 4 + 16 + WRAPPED_KEY_LEN + NONCE_LEN;
/// Refuse to decrypt absurdly large manifests (DoS guard): 512 MiB.
const MAX_MANIFEST_LEN: usize = 512 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChunkEntry {
    pub index: u64,
    pub offset: u64,
    pub len: u64,
    pub plaintext_sha256: String,
    pub ciphertext_sha256: String,
    pub ciphertext_size: u64,
    pub nonce: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    pub manifest_format: u16,
    pub protocol_version: u16,
    pub vault_id: VaultId,
    pub asset_id: AssetId,
    pub version_id: VersionId,
    pub version_number: u32,
    pub original_name: String,
    pub media_type: String,
    pub mime_type: Option<String>,
    pub file_size: u64,
    pub sha256: String,
    pub source_mtime_unix_ns: Option<i64>,
    pub chunk_size: u64,
    pub key_version: u32,
    pub created_at: String,
    pub chunks: Vec<ChunkEntry>,
}

impl Manifest {
    pub fn sha256_bytes(&self) -> Result<Hash32> {
        tv_core::parse_hex32(&self.sha256)
    }

    /// Structural validation: chunks contiguous, ordered, sized as planned.
    pub fn validate(&self) -> Result<()> {
        if self.manifest_format != MANIFEST_FORMAT {
            return Err(Error::UnsupportedVersion(self.manifest_format));
        }
        if self.protocol_version != PROTOCOL_VERSION {
            return Err(Error::UnsupportedVersion(self.protocol_version));
        }
        if self.chunk_size == 0 {
            return Err(Error::Corrupt("manifest chunk_size is zero".into()));
        }
        let expected = self.file_size.div_ceil(self.chunk_size);
        if self.chunks.len() as u64 != expected {
            return Err(Error::Corrupt(format!(
                "manifest has {} chunks, expected {expected}",
                self.chunks.len()
            )));
        }
        let mut offset = 0u64;
        for (i, c) in self.chunks.iter().enumerate() {
            let want_len = (self.file_size - offset).min(self.chunk_size);
            if c.index != i as u64 || c.offset != offset || c.len != want_len {
                return Err(Error::Corrupt(format!(
                    "manifest chunk {i} out of order or mis-sized"
                )));
            }
            if c.ciphertext_size != c.len + tv_core::protocol::CHUNK_OVERHEAD {
                return Err(Error::Corrupt(format!(
                    "manifest chunk {i} ciphertext size wrong"
                )));
            }
            tv_core::parse_hex32(&c.plaintext_sha256)?;
            tv_core::parse_hex32(&c.ciphertext_sha256)?;
            offset += c.len;
        }
        tv_core::parse_hex32(&self.sha256)?;
        validate_file_name(&self.original_name)?;
        Ok(())
    }
}

/// Restored names come from (authenticated) manifests, but we still refuse
/// anything that could escape the destination directory.
pub fn validate_file_name(name: &str) -> Result<()> {
    let bad = name.is_empty()
        || name == "."
        || name == ".."
        || name.contains('/')
        || name.contains('\\')
        || name.contains('\0')
        || name.contains(':')
        || name.len() > 1024;
    if bad {
        return Err(Error::Corrupt("unsafe file name in manifest".into()));
    }
    Ok(())
}

pub struct SealedManifest {
    pub object: Vec<u8>,
    pub ciphertext_sha256: Hash32,
}

fn header(
    key_version: u32,
    version_id: &VersionId,
    wrapped: &WrappedKey,
    nonce: &[u8; NONCE_LEN],
) -> Vec<u8> {
    let mut h = Vec::with_capacity(HEADER_LEN);
    h.extend_from_slice(MANIFEST_MAGIC);
    h.extend_from_slice(&MANIFEST_FORMAT.to_be_bytes());
    h.extend_from_slice(&key_version.to_be_bytes());
    h.extend_from_slice(version_id.as_bytes());
    h.extend_from_slice(&wrapped.0);
    h.extend_from_slice(nonce);
    h
}

fn aad(header: &[u8]) -> Vec<u8> {
    let mut a = AAD_LABEL_MANIFEST.to_vec();
    a.extend_from_slice(header);
    a
}

/// Encrypt a manifest under the version's DEK, embedding the wrapped DEK.
pub fn seal_manifest(
    m: &Manifest,
    dek: &SecretKey,
    wrapped_dek: &WrappedKey,
) -> Result<SealedManifest> {
    m.validate()?;
    let nonce = random_nonce()?;
    let h = header(m.key_version, &m.version_id, wrapped_dek, &nonce);
    let mut body = serde_json::to_vec(m).map_err(|e| Error::Corrupt(e.to_string()))?;
    let tag = encrypt_detached(dek, &nonce, &aad(&h), &mut body)?;
    let mut object = h;
    object.extend_from_slice(&body);
    object.extend_from_slice(&tag);
    let ciphertext_sha256 = tv_hasher::sha256(&object);
    Ok(SealedManifest {
        object,
        ciphertext_sha256,
    })
}

pub struct OpenedManifest {
    pub manifest: Manifest,
    pub dek: SecretKey,
    pub wrapped_dek: WrappedKey,
}

/// Peek at the public header without decrypting (version_id, key_version).
pub fn peek_header(object: &[u8]) -> Result<(VersionId, u32)> {
    if object.len() < HEADER_LEN + TAG_LEN || &object[..4] != MANIFEST_MAGIC {
        return Err(Error::Corrupt("not a TeleVault manifest".into()));
    }
    let fmt = u16::from_be_bytes([object[4], object[5]]);
    if fmt != MANIFEST_FORMAT {
        return Err(Error::UnsupportedVersion(fmt));
    }
    let kv = u32::from_be_bytes(object[6..10].try_into().unwrap());
    let vid: [u8; 16] = object[10..26].try_into().unwrap();
    Ok((VersionId::from_bytes(vid), kv))
}

/// Decrypt and validate a manifest object with the master key. Any
/// tampering with header, wrapped DEK or body fails authentication.
pub fn open_manifest(object: &[u8], master_key: &SecretKey) -> Result<OpenedManifest> {
    if object.len() > MAX_MANIFEST_LEN {
        return Err(Error::Corrupt("manifest too large".into()));
    }
    let (version_id, key_version) = peek_header(object)?;
    let h = &object[..HEADER_LEN];
    let wrapped_dek = WrappedKey::from_slice(&h[26..26 + WRAPPED_KEY_LEN])?;
    let nonce: [u8; NONCE_LEN] = h[26 + WRAPPED_KEY_LEN..].try_into().unwrap();
    let dek = unwrap_dek(master_key, &wrapped_dek, &version_id, key_version)?;
    let tag: [u8; TAG_LEN] = object[object.len() - TAG_LEN..].try_into().unwrap();
    let mut body = object[HEADER_LEN..object.len() - TAG_LEN].to_vec();
    decrypt_detached(&dek, &nonce, &aad(h), &mut body, &tag)?;
    let manifest: Manifest =
        serde_json::from_slice(&body).map_err(|e| Error::Corrupt(format!("manifest json: {e}")))?;
    if manifest.version_id != version_id || manifest.key_version != key_version {
        return Err(Error::Integrity(
            "manifest header does not match body".into(),
        ));
    }
    manifest.validate()?;
    Ok(OpenedManifest {
        manifest,
        dek,
        wrapped_dek,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tv_crypto::keyring::new_wrapped_dek;

    fn sample(file_size: u64, chunk_size: u64) -> Manifest {
        let n = file_size.div_ceil(chunk_size);
        let chunks = (0..n)
            .map(|i| {
                let len = (file_size - i * chunk_size).min(chunk_size);
                ChunkEntry {
                    index: i,
                    offset: i * chunk_size,
                    len,
                    plaintext_sha256: "11".repeat(32),
                    ciphertext_sha256: "22".repeat(32),
                    ciphertext_size: len + tv_core::protocol::CHUNK_OVERHEAD,
                    nonce: "00".repeat(12),
                }
            })
            .collect();
        Manifest {
            manifest_format: MANIFEST_FORMAT,
            protocol_version: PROTOCOL_VERSION,
            vault_id: VaultId::new(),
            asset_id: AssetId::new(),
            version_id: VersionId::new(),
            version_number: 1,
            original_name: "IMG_0001.HEIC".into(),
            media_type: "photo".into(),
            mime_type: Some("image/heic".into()),
            file_size,
            sha256: "33".repeat(32),
            source_mtime_unix_ns: Some(1_700_000_000_000_000_000),
            chunk_size,
            key_version: 1,
            created_at: "2026-12-20T00:00:00.000Z".into(),
            chunks,
        }
    }

    #[test]
    fn roundtrip_and_hides_filename() {
        let mk = SecretKey::random().unwrap();
        let m = sample(10_000, 4096);
        let (dek, w) = new_wrapped_dek(&mk, &m.version_id, 1).unwrap();
        let s = seal_manifest(&m, &dek, &w).unwrap();
        assert!(!s.object.windows(8).any(|x| x == b"IMG_0001"));
        let o = open_manifest(&s.object, &mk).unwrap();
        assert_eq!(o.manifest, m);
        assert_eq!(o.dek.expose(), dek.expose());
        assert_eq!(peek_header(&s.object).unwrap(), (m.version_id, 1));
    }

    #[test]
    fn tampering_and_wrong_key_rejected() {
        let mk = SecretKey::random().unwrap();
        let m = sample(10_000, 4096);
        let (dek, w) = new_wrapped_dek(&mk, &m.version_id, 1).unwrap();
        let s = seal_manifest(&m, &dek, &w).unwrap();
        for pos in [
            6usize,
            12,
            40,
            HEADER_LEN - 1,
            HEADER_LEN + 3,
            s.object.len() - 2,
        ] {
            let mut o = s.object.clone();
            o[pos] ^= 0x10;
            assert!(
                open_manifest(&o, &mk).is_err(),
                "tamper at {pos} not detected"
            );
        }
        assert!(open_manifest(&s.object, &SecretKey::random().unwrap()).is_err());
    }

    #[test]
    fn structural_validation() {
        let mut m = sample(10_000, 4096);
        m.chunks.swap(0, 1);
        assert!(m.validate().is_err());
        let mut m = sample(10_000, 4096);
        m.chunks.pop();
        assert!(m.validate().is_err());
        let mut m = sample(10_000, 4096);
        m.original_name = "../../evil.exe".into();
        assert!(m.validate().is_err());
        let m = sample(0, 4096);
        assert!(m.validate().is_ok() && m.chunks.is_empty());
    }
}

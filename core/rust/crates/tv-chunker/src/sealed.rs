//! Encrypted chunk object:
//!
//! ```text
//! header  = "TVC1" | protocol_version u16 BE | key_version u32 BE | nonce[12]
//! object  = header | AES-256-GCM ciphertext | tag[16]
//! AAD     = "televault/chunk/v1" | header | asset_id[16] | version_id[16]
//!           | chunk_index u64 BE | plaintext_len u64 BE
//! ```
//!
//! Binding asset/version/index/length into the AAD means a chunk cannot be
//! moved to another file, another position, or truncated without detection.

use tv_core::protocol::{
    AAD_LABEL_CHUNK, CHUNK_HEADER_LEN, CHUNK_MAGIC, NONCE_LEN, PROTOCOL_VERSION, TAG_LEN,
};
use tv_core::{AssetId, Error, Hash32, Result, VersionId};
use tv_crypto::{decrypt_detached, encrypt_detached, Nonce96, SecretKey, Tag128};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChunkBinding {
    pub asset_id: AssetId,
    pub version_id: VersionId,
    pub chunk_index: u64,
    pub plaintext_len: u64,
    pub key_version: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChunkHeader {
    pub protocol_version: u16,
    pub key_version: u32,
    pub nonce: Nonce96,
}

pub struct SealedChunk {
    /// The complete object to store at a destination.
    pub object: Vec<u8>,
    pub nonce: Nonce96,
    pub tag: Tag128,
    pub plaintext_sha256: Hash32,
    pub ciphertext_sha256: Hash32,
}

fn header_bytes(key_version: u32, nonce: &Nonce96) -> [u8; CHUNK_HEADER_LEN] {
    let mut h = [0u8; CHUNK_HEADER_LEN];
    h[..4].copy_from_slice(CHUNK_MAGIC);
    h[4..6].copy_from_slice(&PROTOCOL_VERSION.to_be_bytes());
    h[6..10].copy_from_slice(&key_version.to_be_bytes());
    h[10..].copy_from_slice(nonce);
    h
}

fn aad(header: &[u8], b: &ChunkBinding) -> Vec<u8> {
    let mut a = Vec::with_capacity(AAD_LABEL_CHUNK.len() + header.len() + 48);
    a.extend_from_slice(AAD_LABEL_CHUNK);
    a.extend_from_slice(header);
    a.extend_from_slice(b.asset_id.as_bytes());
    a.extend_from_slice(b.version_id.as_bytes());
    a.extend_from_slice(&b.chunk_index.to_be_bytes());
    a.extend_from_slice(&b.plaintext_len.to_be_bytes());
    a
}

pub fn parse_header(object: &[u8]) -> Result<ChunkHeader> {
    if object.len() < CHUNK_HEADER_LEN + TAG_LEN {
        return Err(Error::Corrupt("chunk object too short".into()));
    }
    if &object[..4] != CHUNK_MAGIC {
        return Err(Error::Corrupt("bad chunk magic".into()));
    }
    let pv = u16::from_be_bytes([object[4], object[5]]);
    if pv != PROTOCOL_VERSION {
        return Err(Error::UnsupportedVersion(pv));
    }
    let key_version = u32::from_be_bytes(object[6..10].try_into().unwrap());
    let nonce: Nonce96 = object[10..10 + NONCE_LEN].try_into().unwrap();
    Ok(ChunkHeader {
        protocol_version: pv,
        key_version,
        nonce,
    })
}

/// Encrypt one chunk. `plaintext` is consumed as the working buffer to avoid a
/// second chunk-sized allocation.
///
/// `nonce` must be fresh ([`tv_crypto::random_nonce`]) unless the caller is
/// re-creating the identical object for identical plaintext (hash-checked).
pub fn seal_chunk(
    dek: &SecretKey,
    binding: &ChunkBinding,
    nonce: Nonce96,
    plaintext: &[u8],
) -> Result<SealedChunk> {
    if plaintext.len() as u64 != binding.plaintext_len {
        return Err(Error::InvalidInput("binding length mismatch".into()));
    }
    let plaintext_sha256 = tv_hasher::sha256(plaintext);
    let header = header_bytes(binding.key_version, &nonce);
    let mut object = Vec::with_capacity(CHUNK_HEADER_LEN + plaintext.len() + TAG_LEN);
    object.extend_from_slice(&header);
    object.extend_from_slice(plaintext);
    let tag = encrypt_detached(
        dek,
        &nonce,
        &aad(&header, binding),
        &mut object[CHUNK_HEADER_LEN..],
    )?;
    object.extend_from_slice(&tag);
    let ciphertext_sha256 = tv_hasher::sha256(&object);
    Ok(SealedChunk {
        object,
        nonce,
        tag,
        plaintext_sha256,
        ciphertext_sha256,
    })
}

/// Verify and decrypt a chunk object. Checks, in order: object hash (if
/// given), header, AEAD tag (which authenticates binding + header), and the
/// plaintext hash (if given). Decrypts in place and returns the plaintext.
pub fn open_chunk(
    dek: &SecretKey,
    binding: &ChunkBinding,
    mut object: Vec<u8>,
    expected_ciphertext_sha256: Option<&Hash32>,
    expected_plaintext_sha256: Option<&Hash32>,
) -> Result<Vec<u8>> {
    if let Some(exp) = expected_ciphertext_sha256 {
        if &tv_hasher::sha256(&object) != exp {
            return Err(Error::Integrity(format!(
                "chunk {} ciphertext hash mismatch",
                binding.chunk_index
            )));
        }
    }
    let h = parse_header(&object)?;
    if h.key_version != binding.key_version {
        return Err(Error::Integrity("chunk key version mismatch".into()));
    }
    let body_len = object.len() - CHUNK_HEADER_LEN - TAG_LEN;
    if body_len as u64 != binding.plaintext_len {
        return Err(Error::Integrity(format!(
            "chunk {} length mismatch",
            binding.chunk_index
        )));
    }
    let header = object[..CHUNK_HEADER_LEN].to_vec();
    let tag: Tag128 = object[object.len() - TAG_LEN..].try_into().unwrap();
    object.truncate(object.len() - TAG_LEN);
    let a = aad(&header, binding);
    decrypt_detached(dek, &h.nonce, &a, &mut object[CHUNK_HEADER_LEN..], &tag)?;
    object.drain(..CHUNK_HEADER_LEN);
    if let Some(exp) = expected_plaintext_sha256 {
        if &tv_hasher::sha256(&object) != exp {
            return Err(Error::Integrity(format!(
                "chunk {} plaintext hash mismatch",
                binding.chunk_index
            )));
        }
    }
    Ok(object)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tv_crypto::random_nonce;

    fn ctx() -> (SecretKey, AssetId, VersionId) {
        (
            SecretKey::random().unwrap(),
            AssetId::new(),
            VersionId::new(),
        )
    }
    fn b(a: AssetId, v: VersionId, idx: u64, len: u64) -> ChunkBinding {
        ChunkBinding {
            asset_id: a,
            version_id: v,
            chunk_index: idx,
            plaintext_len: len,
            key_version: 1,
        }
    }

    #[test]
    fn roundtrip_including_empty_chunk() {
        let (k, a, v) = ctx();
        for data in [vec![], vec![7u8; 1], vec![9u8; 100_000]] {
            let bd = b(a, v, 3, data.len() as u64);
            let s = seal_chunk(&k, &bd, random_nonce().unwrap(), &data).unwrap();
            assert_eq!(s.object.len(), data.len() + CHUNK_HEADER_LEN + TAG_LEN);
            let pt = open_chunk(
                &k,
                &bd,
                s.object.clone(),
                Some(&s.ciphertext_sha256),
                Some(&s.plaintext_sha256),
            )
            .unwrap();
            assert_eq!(pt, data);
        }
    }

    #[test]
    fn ciphertext_does_not_contain_plaintext() {
        let (k, a, v) = ctx();
        let data = b"PRIVATE-PHOTO-BYTES-0123456789".repeat(100);
        let s = seal_chunk(
            &k,
            &b(a, v, 0, data.len() as u64),
            random_nonce().unwrap(),
            &data,
        )
        .unwrap();
        assert!(!s.object.windows(20).any(|w| w == &data[..20]));
    }

    #[test]
    fn wrong_position_version_asset_or_length_is_rejected() {
        let (k, a, v) = ctx();
        let data = vec![1u8; 4096];
        let bd = b(a, v, 5, 4096);
        let s = seal_chunk(&k, &bd, random_nonce().unwrap(), &data).unwrap();
        // wrong ordering: chunk 5 presented as chunk 6
        assert!(open_chunk(&k, &b(a, v, 6, 4096), s.object.clone(), None, None).is_err());
        // moved to another version / asset
        assert!(open_chunk(
            &k,
            &b(a, VersionId::new(), 5, 4096),
            s.object.clone(),
            None,
            None
        )
        .is_err());
        assert!(open_chunk(
            &k,
            &b(AssetId::new(), v, 5, 4096),
            s.object.clone(),
            None,
            None
        )
        .is_err());
        // claimed length differs
        assert!(open_chunk(&k, &b(a, v, 5, 4095), s.object.clone(), None, None).is_err());
    }

    #[test]
    fn corruption_anywhere_is_detected() {
        let (k, a, v) = ctx();
        let data = vec![42u8; 1000];
        let bd = b(a, v, 0, 1000);
        let s = seal_chunk(&k, &bd, random_nonce().unwrap(), &data).unwrap();
        for pos in [
            0usize,
            5,
            8,
            12,
            CHUNK_HEADER_LEN,
            CHUNK_HEADER_LEN + 500,
            s.object.len() - 1,
        ] {
            let mut o = s.object.clone();
            o[pos] ^= 0x01;
            assert!(
                open_chunk(&k, &bd, o.clone(), None, None).is_err(),
                "flip at {pos} not detected"
            );
            assert!(matches!(
                open_chunk(&k, &bd, o, Some(&s.ciphertext_sha256), None),
                Err(Error::Integrity(_))
            ));
        }
        // truncated object
        let mut o = s.object.clone();
        o.truncate(o.len() - 1);
        assert!(open_chunk(&k, &bd, o, None, None).is_err());
    }

    #[test]
    fn same_nonce_same_plaintext_reproduces_identical_object() {
        // Basis for safe re-upload to a second destination (CHUNKING_PROTOCOL §5).
        let (k, a, v) = ctx();
        let data = vec![3u8; 2048];
        let bd = b(a, v, 1, 2048);
        let n = random_nonce().unwrap();
        let s1 = seal_chunk(&k, &bd, n, &data).unwrap();
        let s2 = seal_chunk(&k, &bd, n, &data).unwrap();
        assert_eq!(s1.object, s2.object);
    }
}

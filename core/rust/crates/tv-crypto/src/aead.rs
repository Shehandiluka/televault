use aes_gcm::aead::AeadInPlace;
use aes_gcm::{Aes256Gcm, KeyInit};
use tv_core::protocol::{NONCE_LEN, TAG_LEN};
use tv_core::{Error, Result};

use crate::SecretKey;

pub type Nonce96 = [u8; NONCE_LEN];
pub type Tag128 = [u8; TAG_LEN];

/// A fresh random 96-bit nonce from the OS CSPRNG.
pub fn random_nonce() -> Result<Nonce96> {
    let mut n = [0u8; NONCE_LEN];
    crate::random_bytes(&mut n)?;
    Ok(n)
}

/// Encrypt `buf` in place with AES-256-GCM; returns the 128-bit tag.
///
/// The caller is responsible for nonce uniqueness under `key`. TeleVault
/// callers use [`random_nonce`] for new data, and only reuse a stored nonce to
/// re-create byte-identical ciphertext for byte-identical plaintext (see
/// docs/CHUNKING_PROTOCOL.md §5), which leaks nothing.
pub fn encrypt_detached(
    key: &SecretKey,
    nonce: &Nonce96,
    aad: &[u8],
    buf: &mut [u8],
) -> Result<Tag128> {
    let cipher = Aes256Gcm::new_from_slice(key.expose())
        .map_err(|_| Error::Crypto("invalid key length".into()))?;
    let tag = cipher
        .encrypt_in_place_detached(nonce.into(), aad, buf)
        .map_err(|_| Error::Crypto("encryption failed".into()))?;
    Ok(tag.into())
}

/// Decrypt `buf` in place, verifying the tag and associated data.
/// On failure `buf` contents are unspecified and must be discarded.
pub fn decrypt_detached(
    key: &SecretKey,
    nonce: &Nonce96,
    aad: &[u8],
    buf: &mut [u8],
    tag: &Tag128,
) -> Result<()> {
    let cipher = Aes256Gcm::new_from_slice(key.expose())
        .map_err(|_| Error::Crypto("invalid key length".into()))?;
    cipher
        .decrypt_in_place_detached(nonce.into(), aad, buf, tag.into())
        .map_err(|_| Error::AuthenticationFailed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    const VECTORS: &str = include_str!("../../../../../security/test-vectors/aes_gcm.json");

    fn h(v: &Value) -> Vec<u8> {
        hex::decode(v.as_str().unwrap()).unwrap()
    }

    #[test]
    fn nist_known_answer_vectors() {
        let doc: Value = serde_json::from_str(VECTORS).unwrap();
        let vs = doc["vectors"].as_array().unwrap();
        assert!(vs.len() >= 3);
        for v in vs {
            let key = SecretKey::from_bytes(h(&v["key"]).try_into().unwrap());
            let nonce: Nonce96 = h(&v["nonce"]).try_into().unwrap();
            let aad = h(&v["aad"]);
            let mut buf = h(&v["plaintext"]);
            let tag = encrypt_detached(&key, &nonce, &aad, &mut buf).unwrap();
            assert_eq!(
                hex::encode(&buf),
                v["ciphertext"].as_str().unwrap(),
                "{}",
                v["name"]
            );
            assert_eq!(
                hex::encode(tag),
                v["tag"].as_str().unwrap(),
                "{}",
                v["name"]
            );
            decrypt_detached(&key, &nonce, &aad, &mut buf, &tag).unwrap();
            assert_eq!(buf, h(&v["plaintext"]));
        }
    }

    #[test]
    fn tampering_is_detected() {
        let key = SecretKey::random().unwrap();
        let nonce = random_nonce().unwrap();
        let mut buf = b"original bytes".to_vec();
        let tag = encrypt_detached(&key, &nonce, b"aad", &mut buf).unwrap();

        let mut flipped = buf.clone();
        flipped[0] ^= 1;
        assert!(matches!(
            decrypt_detached(&key, &nonce, b"aad", &mut flipped, &tag),
            Err(Error::AuthenticationFailed)
        ));

        let mut b2 = buf.clone();
        assert!(decrypt_detached(&key, &nonce, b"other aad", &mut b2, &tag).is_err());

        let mut b3 = buf.clone();
        let mut bad_tag = tag;
        bad_tag[15] ^= 0x80;
        assert!(decrypt_detached(&key, &nonce, b"aad", &mut b3, &bad_tag).is_err());

        let other = SecretKey::random().unwrap();
        let mut b4 = buf.clone();
        assert!(decrypt_detached(&other, &nonce, b"aad", &mut b4, &tag).is_err());
    }

    #[test]
    fn random_nonces_do_not_repeat_in_large_sample() {
        let mut seen = std::collections::HashSet::new();
        for _ in 0..200_000 {
            assert!(seen.insert(random_nonce().unwrap()), "nonce repeated");
        }
    }
}

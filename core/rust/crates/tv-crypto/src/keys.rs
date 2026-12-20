use tv_core::protocol::{KEY_LEN, NONCE_LEN, TAG_LEN};
use tv_core::{Error, Result};
use zeroize::{Zeroize, Zeroizing};

use crate::aead::{decrypt_detached, encrypt_detached, random_nonce};

/// A 256-bit secret key. Zeroized on drop. Never printed.
pub struct SecretKey(Zeroizing<[u8; KEY_LEN]>);

impl SecretKey {
    pub fn random() -> Result<Self> {
        let mut k = Zeroizing::new([0u8; KEY_LEN]);
        crate::random_bytes(k.as_mut())?;
        Ok(Self(k))
    }
    pub fn from_bytes(mut bytes: [u8; KEY_LEN]) -> Self {
        let k = Zeroizing::new(bytes);
        bytes.zeroize();
        Self(k)
    }
    /// Raw key bytes. Only for passing into cipher constructors.
    pub fn expose(&self) -> &[u8; KEY_LEN] {
        &self.0
    }
}

impl std::fmt::Debug for SecretKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SecretKey(<redacted>)")
    }
}

/// Serialized wrapped key: nonce(12) || ciphertext(32) || tag(16).
pub const WRAPPED_KEY_LEN: usize = NONCE_LEN + KEY_LEN + TAG_LEN;

#[derive(Clone, PartialEq, Eq)]
pub struct WrappedKey(pub [u8; WRAPPED_KEY_LEN]);

impl WrappedKey {
    pub fn from_slice(b: &[u8]) -> Result<Self> {
        let arr: [u8; WRAPPED_KEY_LEN] = b
            .try_into()
            .map_err(|_| Error::Corrupt(format!("wrapped key must be {WRAPPED_KEY_LEN} bytes")))?;
        Ok(Self(arr))
    }
}

impl std::fmt::Debug for WrappedKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "WrappedKey({} bytes)", WRAPPED_KEY_LEN)
    }
}

/// Wrap `key` under `kek` with AES-256-GCM. `aad` binds the wrapped key to its
/// purpose and identity (e.g. version ID + key version) so a wrapped key
/// cannot be swapped into another context.
pub fn wrap_key(kek: &SecretKey, key: &SecretKey, aad: &[u8]) -> Result<WrappedKey> {
    let nonce = random_nonce()?;
    let mut buf = Zeroizing::new(*key.expose());
    let tag = encrypt_detached(kek, &nonce, aad, buf.as_mut())?;
    let mut out = [0u8; WRAPPED_KEY_LEN];
    out[..NONCE_LEN].copy_from_slice(&nonce);
    out[NONCE_LEN..NONCE_LEN + KEY_LEN].copy_from_slice(buf.as_ref());
    out[NONCE_LEN + KEY_LEN..].copy_from_slice(&tag);
    Ok(WrappedKey(out))
}

pub fn unwrap_key(kek: &SecretKey, wrapped: &WrappedKey, aad: &[u8]) -> Result<SecretKey> {
    let w = &wrapped.0;
    let nonce: [u8; NONCE_LEN] = w[..NONCE_LEN].try_into().unwrap();
    let tag: [u8; TAG_LEN] = w[NONCE_LEN + KEY_LEN..].try_into().unwrap();
    let mut buf = Zeroizing::new([0u8; KEY_LEN]);
    buf.copy_from_slice(&w[NONCE_LEN..NONCE_LEN + KEY_LEN]);
    decrypt_detached(kek, &nonce, aad, buf.as_mut(), &tag)?;
    Ok(SecretKey::from_bytes(*buf))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrap_roundtrip_and_context_binding() {
        let kek = SecretKey::random().unwrap();
        let dek = SecretKey::random().unwrap();
        let w = wrap_key(&kek, &dek, b"ctx-A").unwrap();
        let back = unwrap_key(&kek, &w, b"ctx-A").unwrap();
        assert_eq!(back.expose(), dek.expose());
        assert!(matches!(
            unwrap_key(&kek, &w, b"ctx-B"),
            Err(Error::AuthenticationFailed)
        ));
        let other = SecretKey::random().unwrap();
        assert!(unwrap_key(&other, &w, b"ctx-A").is_err());
    }

    #[test]
    fn wrapped_key_does_not_contain_plaintext_key() {
        let kek = SecretKey::random().unwrap();
        let dek = SecretKey::random().unwrap();
        let w = wrap_key(&kek, &dek, b"x").unwrap();
        assert!(!w.0.windows(KEY_LEN).any(|win| win == dek.expose()));
    }

    #[test]
    fn debug_output_is_redacted() {
        let k = SecretKey::random().unwrap();
        let s = format!("{k:?}");
        assert_eq!(s, "SecretKey(<redacted>)");
    }
}

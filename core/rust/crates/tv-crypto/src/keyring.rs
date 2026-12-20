//! Key hierarchy (see docs/SECURITY_MODEL.md):
//!
//! ```text
//! password --Argon2id(salt, params)--> KEK
//! KEK  --AES-256-GCM wrap--> Master Key (MK, random, per key_version)
//! MK   --AES-256-GCM wrap--> Data Encryption Key (DEK, random, per file version)
//! DEK  --AES-256-GCM-------> chunks + manifest of that file version
//! ```
//!
//! The [`VaultKeyHeader`] holds only public parameters and the *wrapped* MK.
//! It is written to every storage target so the data can be recovered with
//! nothing but the storage medium and the password (or, in Phase 7, the
//! Recovery Kit key).

use base64::{engine::general_purpose::STANDARD as B64, Engine};
use serde::{Deserialize, Serialize};
use tv_core::protocol::{AAD_LABEL_DEK_WRAP, AAD_LABEL_MK_WRAP, PROTOCOL_VERSION};
use tv_core::{Error, Result, VaultId, VersionId};

use crate::{derive_key_argon2id, unwrap_key, wrap_key, KdfParams, SecretKey, WrappedKey};

pub const VAULT_HEADER_FORMAT: u16 = 1;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct VaultKeyHeader {
    pub format: u16,
    pub protocol_version: u16,
    pub vault_id: VaultId,
    pub key_version: u32,
    pub kdf: String,
    pub kdf_params: KdfParams,
    /// base64 salt (16+ random bytes)
    pub salt: String,
    /// base64 WrappedKey of the master key
    pub wrapped_master_key: String,
    pub created_at: String,
}

fn mk_aad(vault_id: &VaultId, key_version: u32) -> Vec<u8> {
    let mut a = AAD_LABEL_MK_WRAP.to_vec();
    a.extend_from_slice(vault_id.as_bytes());
    a.extend_from_slice(&key_version.to_be_bytes());
    a
}

/// Associated data for wrapping a per-version DEK under the master key.
pub fn dek_aad(version_id: &VersionId, key_version: u32) -> Vec<u8> {
    let mut a = AAD_LABEL_DEK_WRAP.to_vec();
    a.extend_from_slice(version_id.as_bytes());
    a.extend_from_slice(&key_version.to_be_bytes());
    a
}

impl VaultKeyHeader {
    /// Create a brand-new vault: random MK, wrapped under a password-derived KEK.
    pub fn create(
        password: &[u8],
        params: KdfParams,
        allow_weak_params: bool,
    ) -> Result<(Self, SecretKey)> {
        params.validate(allow_weak_params)?;
        if password.len() < 8 && !allow_weak_params {
            return Err(Error::InvalidInput(
                "password must be at least 8 characters".into(),
            ));
        }
        let vault_id = VaultId::new();
        let key_version = 1u32;
        let mut salt = [0u8; 16];
        crate::random_bytes(&mut salt)?;
        let kek = derive_key_argon2id(password, &salt, &params)?;
        let mk = SecretKey::random()?;
        let wrapped = wrap_key(&kek, &mk, &mk_aad(&vault_id, key_version))?;
        let header = VaultKeyHeader {
            format: VAULT_HEADER_FORMAT,
            protocol_version: PROTOCOL_VERSION,
            vault_id,
            key_version,
            kdf: "argon2id-v19".into(),
            kdf_params: params,
            salt: B64.encode(salt),
            wrapped_master_key: B64.encode(wrapped.0),
            created_at: tv_core::time::now_rfc3339(),
        };
        Ok((header, mk))
    }

    /// Unlock the master key. Wrong password => [`Error::WrongPassword`].
    pub fn unlock(&self, password: &[u8], allow_weak_params: bool) -> Result<SecretKey> {
        if self.format != VAULT_HEADER_FORMAT {
            return Err(Error::UnsupportedVersion(self.format));
        }
        if self.kdf != "argon2id-v19" {
            return Err(Error::InvalidInput(format!("unsupported KDF {}", self.kdf)));
        }
        self.kdf_params.validate(allow_weak_params)?;
        let salt = B64
            .decode(&self.salt)
            .map_err(|_| Error::Corrupt("vault header salt".into()))?;
        let wrapped = WrappedKey::from_slice(
            &B64.decode(&self.wrapped_master_key)
                .map_err(|_| Error::Corrupt("vault header key".into()))?,
        )?;
        let kek = derive_key_argon2id(password, &salt, &self.kdf_params)?;
        unwrap_key(&kek, &wrapped, &mk_aad(&self.vault_id, self.key_version)).map_err(|e| match e {
            Error::AuthenticationFailed => Error::WrongPassword,
            other => other,
        })
    }

    pub fn to_json(&self) -> Result<Vec<u8>> {
        serde_json::to_vec_pretty(self).map_err(|e| Error::Corrupt(e.to_string()))
    }

    pub fn from_json(bytes: &[u8]) -> Result<Self> {
        serde_json::from_slice(bytes).map_err(|e| Error::Corrupt(format!("vault header: {e}")))
    }
}

/// Create a fresh DEK for a file version and wrap it under the MK.
pub fn new_wrapped_dek(
    mk: &SecretKey,
    version_id: &VersionId,
    key_version: u32,
) -> Result<(SecretKey, WrappedKey)> {
    let dek = SecretKey::random()?;
    let w = wrap_key(mk, &dek, &dek_aad(version_id, key_version))?;
    Ok((dek, w))
}

pub fn unwrap_dek(
    mk: &SecretKey,
    wrapped: &WrappedKey,
    version_id: &VersionId,
    key_version: u32,
) -> Result<SecretKey> {
    unwrap_key(mk, wrapped, &dek_aad(version_id, key_version))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn create_unlock_wrong_password() {
        let (h, mk) =
            VaultKeyHeader::create(b"correct horse", KdfParams::INSECURE_TEST_ONLY, true).unwrap();
        let mk2 = h.unlock(b"correct horse", true).unwrap();
        assert_eq!(mk.expose(), mk2.expose());
        assert!(matches!(
            h.unlock(b"wrong horse", true),
            Err(Error::WrongPassword)
        ));
    }

    #[test]
    fn header_json_roundtrips_and_contains_no_plaintext_key() {
        let (h, mk) =
            VaultKeyHeader::create(b"correct horse", KdfParams::INSECURE_TEST_ONLY, true).unwrap();
        let json = h.to_json().unwrap();
        let parsed: VaultKeyHeader = serde_json::from_slice(&json).unwrap();
        assert_eq!(
            parsed.unlock(b"correct horse", true).unwrap().expose(),
            mk.expose()
        );
        let mk_b64 = B64.encode(mk.expose());
        let mk_hex = hex::encode(mk.expose());
        let s = String::from_utf8(json).unwrap();
        assert!(!s.contains(&mk_b64) && !s.contains(&mk_hex));
    }

    #[test]
    fn production_unlock_rejects_weakened_header() {
        let (h, _) =
            VaultKeyHeader::create(b"correct horse", KdfParams::INSECURE_TEST_ONLY, true).unwrap();
        // An attacker who edits the header to cheap params must not be accepted in production mode.
        assert!(h.unlock(b"correct horse", false).is_err());
    }

    #[test]
    fn dek_is_bound_to_version() {
        let mk = SecretKey::random().unwrap();
        let v1 = VersionId::new();
        let v2 = VersionId::new();
        let (dek, w) = new_wrapped_dek(&mk, &v1, 1).unwrap();
        assert_eq!(unwrap_dek(&mk, &w, &v1, 1).unwrap().expose(), dek.expose());
        assert!(unwrap_dek(&mk, &w, &v2, 1).is_err());
        assert!(unwrap_dek(&mk, &w, &v1, 2).is_err());
    }
}

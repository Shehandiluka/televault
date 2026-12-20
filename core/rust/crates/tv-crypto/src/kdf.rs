use argon2::{Algorithm, Argon2, Params, Version};
use serde::{Deserialize, Serialize};
use tv_core::protocol::KEY_LEN;
use tv_core::{Error, Result};
use zeroize::Zeroizing;

use crate::SecretKey;

/// Argon2id cost parameters. Stored next to the salt so they can be raised
/// later without breaking existing vaults.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KdfParams {
    pub m_cost_kib: u32,
    pub t_cost: u32,
    pub p_cost: u32,
}

impl KdfParams {
    /// Production default: RFC 9106 §4 second recommended option
    /// (64 MiB, 3 passes, 4 lanes). Tuned for phones as well as PCs.
    pub const DEFAULT: KdfParams = KdfParams {
        m_cost_kib: 64 * 1024,
        t_cost: 3,
        p_cost: 4,
    };

    /// Cheap parameters for automated tests ONLY.
    pub const INSECURE_TEST_ONLY: KdfParams = KdfParams {
        m_cost_kib: 256,
        t_cost: 1,
        p_cost: 1,
    };

    /// Reject parameters that are too weak to be accepted from a file
    /// (tests excepted, which pass `allow_weak`).
    pub fn validate(&self, allow_weak: bool) -> Result<()> {
        if !allow_weak && (self.m_cost_kib < 19 * 1024 || self.t_cost < 2) {
            return Err(Error::InvalidInput(
                "Argon2id parameters below the OWASP minimum".into(),
            ));
        }
        if self.m_cost_kib > 4 * 1024 * 1024
            || self.t_cost > 64
            || self.p_cost == 0
            || self.p_cost > 64
        {
            return Err(Error::InvalidInput(
                "Argon2id parameters out of range".into(),
            ));
        }
        Ok(())
    }
}

/// Derive a 256-bit key from a password with Argon2id (v1.3).
pub fn derive_key_argon2id(password: &[u8], salt: &[u8], params: &KdfParams) -> Result<SecretKey> {
    derive_raw(password, salt, None, None, params).map(|k| SecretKey::from_bytes(*k))
}

pub(crate) fn derive_raw(
    password: &[u8],
    salt: &[u8],
    secret: Option<&[u8]>,
    ad: Option<&[u8]>,
    p: &KdfParams,
) -> Result<Zeroizing<[u8; KEY_LEN]>> {
    if salt.len() < 16 {
        return Err(Error::InvalidInput("salt must be at least 16 bytes".into()));
    }
    let mut builder = argon2::ParamsBuilder::new();
    builder
        .m_cost(p.m_cost_kib)
        .t_cost(p.t_cost)
        .p_cost(p.p_cost)
        .output_len(KEY_LEN);
    if let Some(ad) = ad {
        builder.data(argon2::AssociatedData::new(ad).map_err(|e| Error::Crypto(e.to_string()))?);
    }
    let params: Params = builder
        .build()
        .map_err(|e| Error::Crypto(format!("argon2 params: {e}")))?;
    let a2 = match secret {
        Some(s) => Argon2::new_with_secret(s, Algorithm::Argon2id, Version::V0x13, params)
            .map_err(|e| Error::Crypto(e.to_string()))?,
        None => Argon2::new(Algorithm::Argon2id, Version::V0x13, params),
    };
    let mut out = Zeroizing::new([0u8; KEY_LEN]);
    a2.hash_password_into(password, salt, out.as_mut())
        .map_err(|e| Error::Crypto(format!("argon2: {e}")))?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    const VECTORS: &str = include_str!("../../../../../security/test-vectors/argon2id.json");

    fn h(v: &Value) -> Vec<u8> {
        hex::decode(v.as_str().unwrap()).unwrap()
    }

    #[test]
    fn rfc9106_argon2id_vector() {
        let doc: Value = serde_json::from_str(VECTORS).unwrap();
        let v = &doc["rfc9106"];
        let p = KdfParams {
            m_cost_kib: v["m_cost_kib"].as_u64().unwrap() as u32,
            t_cost: v["t_cost"].as_u64().unwrap() as u32,
            p_cost: v["p_cost"].as_u64().unwrap() as u32,
        };
        let out = derive_raw(
            &h(&v["password"]),
            &h(&v["salt"]),
            Some(&h(&v["secret"])),
            Some(&h(&v["ad"])),
            &p,
        )
        .unwrap();
        assert_eq!(hex::encode(*out), v["tag"].as_str().unwrap());
    }

    #[test]
    fn reference_implementation_vectors() {
        let doc: Value = serde_json::from_str(VECTORS).unwrap();
        for v in doc["reference_impl"].as_array().unwrap() {
            let p = KdfParams {
                m_cost_kib: v["m_cost_kib"].as_u64().unwrap() as u32,
                t_cost: v["t_cost"].as_u64().unwrap() as u32,
                p_cost: v["p_cost"].as_u64().unwrap() as u32,
            };
            let k = derive_key_argon2id(&h(&v["password_hex"]), &h(&v["salt_hex"]), &p).unwrap();
            assert_eq!(hex::encode(k.expose()), v["tag"].as_str().unwrap());
        }
    }

    #[test]
    fn weak_params_rejected_unless_test() {
        assert!(KdfParams::INSECURE_TEST_ONLY.validate(false).is_err());
        assert!(KdfParams::INSECURE_TEST_ONLY.validate(true).is_ok());
        assert!(KdfParams::DEFAULT.validate(false).is_ok());
    }

    #[test]
    fn short_salt_rejected() {
        assert!(derive_key_argon2id(b"pw", b"short", &KdfParams::INSECURE_TEST_ONLY).is_err());
    }
}

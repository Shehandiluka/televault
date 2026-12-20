use serde::{Deserialize, Serialize};
use tv_core::{Error, Result, VaultId};
use tv_storage::{ObjectKey, RemoteLocator};

/// Persisted per copy in `backup_copies.remote_locator` (JSON).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TelegramLocator {
    /// chat id
    pub c: i64,
    /// message id
    pub m: i64,
    /// remote unique file id (stable across sessions)
    #[serde(default)]
    pub u: String,
    /// object size in bytes
    pub s: u64,
}

impl TelegramLocator {
    pub fn to_remote(&self) -> RemoteLocator {
        RemoteLocator(serde_json::to_string(self).expect("locator serializes"))
    }
    pub fn parse(l: &RemoteLocator) -> Result<Self> {
        serde_json::from_str(&l.0).map_err(|_| Error::InvalidInput("not a Telegram locator".into()))
    }
}

/// Opaque per-object word: hex(SHA-256(vault_id | key))[..24], prefixed with
/// a letter so Telegram's search tokenizer treats it as one word.
pub fn search_word_for(vault: &VaultId, key: &ObjectKey) -> String {
    let k = match key {
        ObjectKey::VaultHeader => return "tvvault".into(),
        ObjectKey::Chunk { version_id, index } => format!("c:{version_id}:{index}"),
        ObjectKey::Manifest { version_id } => format!("m:{version_id}"),
    };
    let mut buf = vault.as_bytes().to_vec();
    buf.extend_from_slice(k.as_bytes());
    let h = tv_hasher::sha256(&buf);
    format!("t{}", &hex::encode(h)[..24])
}

/// Caption: fixed words for listing + the opaque tag. No names, no hashes of content.
pub fn caption_for(vault: &VaultId, key: &ObjectKey) -> String {
    match key {
        ObjectKey::VaultHeader => "tvbackup tvvault".into(),
        ObjectKey::Chunk { .. } => format!("tvbackup tvchunk {}", search_word_for(vault, key)),
        ObjectKey::Manifest { .. } => {
            format!("tvbackup tvmanifest {}", search_word_for(vault, key))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tv_core::VersionId;

    #[test]
    fn tags_are_opaque_stable_and_distinct() {
        let v = VaultId::new();
        let ver = VersionId::new();
        let a = search_word_for(
            &v,
            &ObjectKey::Chunk {
                version_id: ver,
                index: 1,
            },
        );
        let b = search_word_for(
            &v,
            &ObjectKey::Chunk {
                version_id: ver,
                index: 2,
            },
        );
        assert_ne!(a, b);
        assert_eq!(
            a,
            search_word_for(
                &v,
                &ObjectKey::Chunk {
                    version_id: ver,
                    index: 1
                }
            )
        );
        assert_ne!(
            a,
            search_word_for(
                &VaultId::new(),
                &ObjectKey::Chunk {
                    version_id: ver,
                    index: 1
                }
            )
        );
        assert!(!a.contains(&ver.to_string()));
        let c = caption_for(&v, &ObjectKey::Manifest { version_id: ver });
        assert!(c.starts_with("tvbackup tvmanifest t") && !c.contains(&ver.to_string()));
    }

    #[test]
    fn locator_roundtrip() {
        let l = TelegramLocator {
            c: -100123,
            m: 4567,
            u: "AgAD".into(),
            s: 99,
        };
        assert_eq!(TelegramLocator::parse(&l.to_remote()).unwrap(), l);
        assert!(TelegramLocator::parse(&RemoteLocator("objects/x".into())).is_err());
    }
}

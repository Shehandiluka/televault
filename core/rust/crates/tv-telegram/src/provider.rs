//! StorageProvider over a private Telegram channel.
//!
//! put:    encrypted bytes → temp file → sendMessage(inputMessageDocument) →
//!         wait for updateMessageSendSucceeded (server confirmed) → locator
//! verify: message exists, document size matches, upload completed
//!         (the engine's end-to-end verification then downloads and decrypts
//!         every chunk before a job may complete — so each object is really
//!         retrieved from Telegram once before it counts as backed up)
//! get:    getMessage → downloadFile(synchronous) → read → drop TDLib cache
//! locate: searchChatMessages(opaque tag)  — for recovery without a database

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};
use tv_core::{Error, Hash32, Result, StorageErrorKind as K, TargetId, VaultId};
use tv_storage::{
    ObjectKey, RemoteLocator, RemoteObject, StorageCapabilities, StorageHealth, StorageProvider,
    VerificationResult,
};

use crate::{caption_for, search_word_for, TdClient, TelegramLocator, MAX_OBJECT_SIZE};

pub struct TelegramProvider {
    client: Option<Arc<TdClient>>,
    chat_id: i64,
    vault_id: VaultId,
    temp_dir: PathBuf,
    chunk_size: u64,
}

const SHORT: Duration = Duration::from_secs(30);

impl TelegramProvider {
    /// `client` is None when Telegram is not logged in / not started yet; the
    /// provider then reports itself unavailable (jobs wait, nothing breaks).
    pub fn new(
        client: Option<Arc<TdClient>>,
        chat_id: i64,
        vault_id: VaultId,
        temp_dir: PathBuf,
        chunk_size: u64,
    ) -> Self {
        Self {
            client,
            chat_id,
            vault_id,
            temp_dir,
            chunk_size,
        }
    }

    fn client(&self) -> Result<&Arc<TdClient>> {
        let c = self.client.as_ref().ok_or_else(|| {
            Error::storage(
                K::Unavailable,
                "Telegram is not connected (log in from the app)",
            )
        })?;
        match c.auth_state() {
            crate::AuthState::Ready => Ok(c),
            s => Err(Error::storage(
                K::Unavailable,
                format!("Telegram not logged in ({})", s.name()),
            )),
        }
    }

    fn document_file(msg: &Value) -> Result<&Value> {
        let f = &msg["content"]["document"]["document"];
        if f.is_null() {
            return Err(Error::storage(
                K::Corrupt,
                "Telegram message has no document",
            ));
        }
        Ok(f)
    }

    fn locator_from_message(&self, msg: &Value, size: u64) -> Result<TelegramLocator> {
        let f = Self::document_file(msg)?;
        Ok(TelegramLocator {
            c: msg["chat_id"].as_i64().unwrap_or(self.chat_id),
            m: msg["id"]
                .as_i64()
                .ok_or_else(|| Error::storage(K::Other, "message without id"))?,
            u: f["remote"]["unique_id"].as_str().unwrap_or("").to_string(),
            s: size,
        })
    }

    fn get_message(&self, l: &TelegramLocator) -> Result<Value> {
        self.client()?.request(
            json!({"@type": "getMessage", "chat_id": l.c, "message_id": l.m}),
            SHORT,
        )
    }

    fn search(&self, word: &str, from_message_id: i64, limit: i32) -> Result<Value> {
        self.client()?.request(
            json!({
                "@type": "searchChatMessages",
                "chat_id": self.chat_id,
                "query": word,
                "from_message_id": from_message_id,
                "offset": 0,
                "limit": limit,
                "filter": {"@type": "searchMessagesFilterDocument"},
            }),
            Duration::from_secs(60),
        )
    }

    /// Upload timeout: generous, proportional to size (≥ 20 KB/s worst case).
    fn upload_timeout(len: usize) -> Duration {
        Duration::from_secs(120 + (len as u64 / (20 * 1024)))
    }
}

impl StorageProvider for TelegramProvider {
    fn kind(&self) -> &'static str {
        "telegram"
    }

    fn capabilities(&self) -> StorageCapabilities {
        StorageCapabilities {
            max_object_size: Some(MAX_OBJECT_SIZE),
            preferred_chunk_size: self.chunk_size,
            atomic_replace: false,
        }
    }

    fn initialize(&self, _target: &TargetId, vault: &VaultId) -> Result<()> {
        let c = self.client()?;
        c.request(json!({"@type": "getChat", "chat_id": self.chat_id}), SHORT)?;
        // A channel that already holds another vault's header is refused.
        if let Some(loc) = self.locate(&ObjectKey::VaultHeader)? {
            let hdr = self.get_object(&loc)?;
            let v: Value = serde_json::from_slice(&hdr)
                .map_err(|_| Error::storage(K::Corrupt, "vault header unreadable"))?;
            if v["vault_id"].as_str() != Some(&vault.to_string()) {
                return Err(Error::InvalidInput(
                    "this Telegram channel belongs to a different TeleVault vault".into(),
                ));
            }
        }
        Ok(())
    }

    fn health_check(&self) -> Result<StorageHealth> {
        match self.client() {
            Ok(c) => {
                let conn = c.connection_state();
                if conn == "connectionStateWaitingForNetwork" {
                    return Ok(StorageHealth {
                        available: false,
                        free_bytes: None,
                        message: "no network".into(),
                    });
                }
                match c.request(json!({"@type": "getChat", "chat_id": self.chat_id}), SHORT) {
                    Ok(_) => Ok(StorageHealth {
                        available: true,
                        free_bytes: None,
                        message: "ok".into(),
                    }),
                    Err(e) => Ok(StorageHealth {
                        available: false,
                        free_bytes: None,
                        message: e.to_string(),
                    }),
                }
            }
            Err(e) => Ok(StorageHealth {
                available: false,
                free_bytes: None,
                message: e.to_string(),
            }),
        }
    }

    fn put_object(&self, key: &ObjectKey, data: &[u8]) -> Result<RemoteObject> {
        if data.len() as u64 > MAX_OBJECT_SIZE {
            return Err(Error::storage(K::TooLarge, "object exceeds Telegram limit"));
        }
        let c = self.client()?.clone();
        std::fs::create_dir_all(&self.temp_dir)?;
        let mut rnd = [0u8; 8];
        tv_crypto::random_bytes(&mut rnd)?;
        // Neutral file name: reveals nothing about the content.
        let path = self.temp_dir.join(format!("{}.bin", hex::encode(rnd)));
        std::fs::write(&path, data)?;
        let result = (|| -> Result<RemoteObject> {
            let sent = c.request(
                json!({
                    "@type": "sendMessage",
                    "chat_id": self.chat_id,
                    "input_message_content": {
                        "@type": "inputMessageDocument",
                        "document": {
                            "@type": "inputDocument",
                            "document": {"@type": "inputFileLocal", "path": path.to_string_lossy()},
                            "disable_content_type_detection": true
                        },
                        "caption": {"@type": "formattedText", "text": caption_for(&self.vault_id, key), "entities": []}
                    }
                }),
                Duration::from_secs(60),
            )?;
            let old_id = sent["id"]
                .as_i64()
                .ok_or_else(|| Error::storage(K::Other, "sendMessage returned no id"))?;
            let msg = c.wait_send(old_id, Self::upload_timeout(data.len()))?;
            let loc = self.locator_from_message(&msg, data.len() as u64)?;
            // Drop TDLib's reference to our temp file.
            if let Some(fid) = Self::document_file(&msg)
                .ok()
                .and_then(|f| f["id"].as_i64())
            {
                let _ = c.request(json!({"@type": "deleteFile", "file_id": fid}), SHORT);
            }
            Ok(RemoteObject {
                locator: loc.to_remote(),
                size: data.len() as u64,
                sha256: tv_hasher::sha256(data),
            })
        })();
        let _ = std::fs::remove_file(&path);
        result
    }

    fn get_object(&self, locator: &RemoteLocator) -> Result<Vec<u8>> {
        let l = TelegramLocator::parse(locator)?;
        let c = self.client()?.clone();
        let msg = self.get_message(&l)?;
        let f = Self::document_file(&msg)?;
        let fid = f["id"]
            .as_i64()
            .ok_or_else(|| Error::storage(K::Corrupt, "document without file id"))?;
        let file = c.request(
            json!({"@type": "downloadFile", "file_id": fid, "priority": 16, "offset": 0, "limit": 0, "synchronous": true}),
            Duration::from_secs(120 + l.s / (20 * 1024)),
        )?;
        let path = file["local"]["path"].as_str().unwrap_or("");
        if path.is_empty() || file["local"]["is_downloading_completed"] != true {
            return Err(Error::storage(
                K::Unavailable,
                "download from Telegram did not complete",
            ));
        }
        let data =
            std::fs::read(path).map_err(|e| Error::storage(K::Unavailable, e.to_string()))?;
        let _ = c.request(json!({"@type": "deleteFile", "file_id": fid}), SHORT);
        Ok(data)
    }

    fn locate(&self, key: &ObjectKey) -> Result<Option<RemoteLocator>> {
        let word = search_word_for(&self.vault_id, key);
        let found = self.search(&word, 0, 20)?;
        let caption = caption_for(&self.vault_id, key);
        // Newest first: the most recent upload of this key wins.
        for m in found["messages"].as_array().into_iter().flatten() {
            if m["content"]["caption"]["text"].as_str() == Some(caption.as_str()) {
                let size = Self::document_file(m)?["size"].as_u64().unwrap_or(0);
                return Ok(Some(self.locator_from_message(m, size)?.to_remote()));
            }
        }
        Ok(None)
    }

    fn verify(
        &self,
        locator: &RemoteLocator,
        _expected: &Hash32,
        expected_size: u64,
    ) -> Result<VerificationResult> {
        let l = TelegramLocator::parse(locator)?;
        let msg = match self.get_message(&l) {
            Ok(m) => m,
            Err(e) if e.code() == tv_core::ErrorCode::StorageNotFound => {
                return Ok(VerificationResult::Missing)
            }
            Err(e) => return Err(e),
        };
        let f = match Self::document_file(&msg) {
            Ok(f) => f,
            Err(_) => return Ok(VerificationResult::Missing),
        };
        let size = f["size"].as_u64().unwrap_or(0);
        if size != expected_size {
            return Ok(VerificationResult::SizeMismatch { actual: size });
        }
        if f["remote"]["is_uploading_completed"] != true {
            return Ok(VerificationResult::Missing);
        }
        Ok(VerificationResult::Ok)
    }

    fn read_vault_header(&self) -> Result<Vec<u8>> {
        let loc = self.locate(&ObjectKey::VaultHeader)?.ok_or_else(|| {
            Error::storage(K::NotFound, "no TeleVault vault in this Telegram channel")
        })?;
        self.get_object(&loc)
    }

    fn list_manifests(&self) -> Result<Vec<RemoteLocator>> {
        let mut out = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let mut from = 0i64;
        loop {
            let found = self.search("tvmanifest", from, 100)?;
            let msgs = found["messages"].as_array().cloned().unwrap_or_default();
            for m in &msgs {
                let cap = m["content"]["caption"]["text"].as_str().unwrap_or("");
                // keep only the newest message per manifest tag
                if cap.starts_with("tvbackup tvmanifest ") && seen.insert(cap.to_string()) {
                    let size = Self::document_file(m)?["size"].as_u64().unwrap_or(0);
                    out.push(self.locator_from_message(m, size)?.to_remote());
                }
            }
            let next = found["next_from_message_id"].as_i64().unwrap_or(0);
            if msgs.is_empty() || next == 0 {
                break;
            }
            from = next;
        }
        Ok(out)
    }

    fn delete_object(&self, locator: &RemoteLocator) -> Result<()> {
        let l = TelegramLocator::parse(locator)?;
        self.client()?
            .request(json!({"@type": "deleteMessages", "chat_id": l.c, "message_ids": [l.m], "revoke": true}), SHORT)?;
        Ok(())
    }
}

/// Telegram account / channel helpers used by the app.
pub mod account {
    use super::*;

    pub fn me(c: &TdClient) -> Result<Value> {
        let u = c.request(json!({"@type": "getMe"}), SHORT)?;
        Ok(json!({
            "first_name": u["first_name"], "last_name": u["last_name"],
            "phone": u["phone_number"], "id": u["id"],
        }))
    }

    /// Create the private channel that will hold the encrypted backup.
    pub fn create_channel(c: &TdClient, title: &str) -> Result<i64> {
        let chat = c.request(
            json!({
                "@type": "createNewSupergroupChat",
                "title": title,
                "is_forum": false,
                "is_channel": true,
                "description": "TeleVault encrypted backup. Do not delete or forward messages in this channel.",
                "message_auto_delete_time": 0,
                "for_import": false
            }),
            Duration::from_secs(60),
        )?;
        chat["id"]
            .as_i64()
            .ok_or_else(|| Error::storage(K::Other, "channel creation returned no id"))
    }

    /// Channels of this account that contain a TeleVault vault header.
    pub fn find_vault_channels(c: &TdClient) -> Result<Vec<Value>> {
        let _ = c.request(
            json!({"@type": "loadChats", "chat_list": {"@type": "chatListMain"}, "limit": 200}),
            SHORT,
        );
        let found = c.request(
            json!({
                "@type": "searchMessages",
                "chat_list": {"@type": "chatListMain"},
                "query": "tvvault",
                "offset": "",
                "limit": 50,
                "filter": {"@type": "searchMessagesFilterDocument"},
                "chat_type_filter": {"@type": "searchMessagesChatTypeFilterChannel"},
                "min_date": 0,
                "max_date": 0
            }),
            Duration::from_secs(60),
        )?;
        let mut out = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for m in found["messages"].as_array().into_iter().flatten() {
            if m["content"]["caption"]["text"].as_str() != Some("tvbackup tvvault") {
                continue;
            }
            let id = m["chat_id"].as_i64().unwrap_or(0);
            if !seen.insert(id) {
                continue;
            }
            let title = c
                .request(json!({"@type": "getChat", "chat_id": id}), SHORT)
                .ok()
                .and_then(|ch| ch["title"].as_str().map(str::to_string))
                .unwrap_or_default();
            out.push(json!({"chat_id": id, "title": title}));
        }
        Ok(out)
    }
}

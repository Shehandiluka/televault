//! Telegram commands (`tg_*`) for the apps: login flow, channel discovery,
//! creating / joining a vault on Telegram, adding Telegram as a destination.

use std::time::Duration;

use serde_json::{json, Value};
use tv_core::{Error, Result, StorageErrorKind as K, VaultId};
use tv_storage::StorageProvider;
use tv_telegram::{account, AuthState, TdClient, TelegramProvider};

use super::*;

const CHUNK: u64 = 8 * 1024 * 1024;

fn client() -> Result<std::sync::Arc<TdClient>> {
    TdClient::existing().ok_or_else(|| Error::storage(K::Unavailable, "Telegram not started"))
}

fn state_json(c: &TdClient) -> Value {
    let s = c.auth_state();
    let mut v = json!({ "state": s.name(), "connection": c.connection_state() });
    match &s {
        AuthState::WaitPassword { hint } => v["hint"] = json!(hint),
        AuthState::WaitCode { code_type } => v["code_type"] = json!(code_type),
        AuthState::WaitOtherDevice { link } => v["link"] = json!(link),
        _ => {}
    }
    v
}

/// Send an auth step and wait (briefly) for TDLib to move to the next state.
fn auth_step(q: Value) -> Result<Value> {
    let c = client()?;
    let before = c.auth_state();
    c.request(q, Duration::from_secs(60))?;
    c.wait_auth_change(&before, Duration::from_secs(10));
    Ok(state_json(&c))
}

pub fn dispatch(cmd: &str, a: &Value) -> Result<Value> {
    match cmd {
        "tg_start" => {
            use base64::Engine;
            let c = TdClient::global()?;
            let key = base64::engine::general_purpose::STANDARD
                .decode(arg_str(a, "db_key")?)
                .map_err(|_| Error::InvalidInput("db_key must be base64".into()))?;
            let api_id = a
                .get("api_id")
                .and_then(Value::as_i64)
                .ok_or_else(|| Error::InvalidInput("api_id".into()))?;
            c.start(
                api_id as i32,
                arg_str(a, "api_hash")?,
                arg_str(a, "dir")?,
                &key,
                a.get("device_model")
                    .and_then(Value::as_str)
                    .unwrap_or("TeleVault"),
            )?;
            Ok(state_json(&c))
        }
        "tg_state" => match TdClient::existing() {
            Some(c) => Ok(state_json(&c)),
            None => Ok(json!({ "state": "not_started" })),
        },
        "tg_phone" => auth_step(json!({
            "@type": "setAuthenticationPhoneNumber",
            "phone_number": arg_str(a, "phone")?,
        })),
        "tg_code" => {
            auth_step(json!({ "@type": "checkAuthenticationCode", "code": arg_str(a, "code")? }))
        }
        "tg_password" => auth_step(
            json!({ "@type": "checkAuthenticationPassword", "password": arg_str(a, "password")? }),
        ),
        "tg_email" => auth_step(
            json!({ "@type": "setAuthenticationEmailAddress", "email_address": arg_str(a, "email")? }),
        ),
        "tg_email_code" => auth_step(json!({
            "@type": "checkAuthenticationEmailCode",
            "code": { "@type": "emailAddressAuthenticationCode", "code": arg_str(a, "code")? },
        })),
        "tg_logout" => {
            let c = client()?;
            c.request(json!({ "@type": "logOut" }), Duration::from_secs(30))?;
            Ok(json!(true))
        }
        "tg_me" => account::me(&*client()?),
        "tg_find_vaults" => Ok(json!(account::find_vault_channels(&*client()?)?)),

        // New vault whose first destination is a new private channel.
        "tg_create_vault" => {
            let c = client()?;
            let db = PathBuf::from(arg_str(a, "db")?);
            let pw = password(a)?;
            let (params, weak) = kdf(a);
            let title = a
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or("TeleVault Backup");
            let mut v = Vault::init(&db, &pw, params, weak)?;
            let chat = account::create_channel(&c, title)?;
            let tid = v.add_telegram_target("Telegram", chat, CHUNK)?;
            let vid = v.vault_id();
            install(v, &db);
            Ok(
                json!({ "vault_id": vid.to_string(), "target_id": tid.to_string(), "chat_id": chat }),
            )
        }

        // Join a vault that lives in a Telegram channel, then import its catalog.
        "tg_join_vault" => {
            let c = client()?;
            let db = PathBuf::from(arg_str(a, "db")?);
            let chat = a
                .get("chat_id")
                .and_then(Value::as_i64)
                .ok_or_else(|| Error::InvalidInput("chat_id".into()))?;
            let pw = password(a)?;
            let (_, weak) = kdf(a);
            // The vault header is found by a fixed tag, independent of the vault id.
            let probe =
                TelegramProvider::new(Some(c), chat, VaultId::new(), std::env::temp_dir(), CHUNK);
            let header = probe.read_vault_header()?;
            let mut v = Vault::join(&db, &header, &pw, weak)?;
            let tid = v.add_telegram_target("Telegram", chat, CHUNK)?;
            let imported = v.import_catalog(&tid)?;
            let vid = v.vault_id();
            install(v, &db);
            Ok(
                json!({ "vault_id": vid.to_string(), "target_id": tid.to_string(), "imported": imported }),
            )
        }

        // Add Telegram as an extra destination to the unlocked vault.
        "tg_add_target" => {
            let c = client()?;
            let chat = match a.get("chat_id").and_then(Value::as_i64) {
                Some(id) => id,
                None => account::create_channel(
                    &c,
                    a.get("title")
                        .and_then(Value::as_str)
                        .unwrap_or("TeleVault Backup"),
                )?,
            };
            let tid = with_vault(|v| v.add_telegram_target("Telegram", chat, CHUNK))?;
            Ok(json!({ "target_id": tid.to_string(), "chat_id": chat }))
        }

        other => Err(Error::InvalidInput(format!("unknown command `{other}`"))),
    }
}

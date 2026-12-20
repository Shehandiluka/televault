//! TeleVault C ABI.
//!
//! One entry point keeps the foreign surface tiny and versioned:
//!
//! ```c
//! char *tv_call(const char *request_json);   // never returns NULL
//! void  tv_string_free(char *s);
//! void  tv_request_stop(void);               // async-safe: stops running jobs at the next chunk
//! ```
//!
//! Request:  `{"cmd": "...", "args": {...}}`
//! Response: `{"ok": true, "data": ...}` or `{"ok": false, "code": "WRONG_PASSWORD", "message": "..."}`
//!
//! Threading: commands that need the unlocked engine are serialized on one
//! mutex. Read-only status commands (`dashboard`, `versions`, `jobs`,
//! `vault_exists`) open their own database connection and never wait for a
//! running backup, so a UI can poll progress while `backup_files` runs.
//! Passwords are wiped from memory after use and never logged.

use std::ffi::{c_char, CStr, CString};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use serde::Deserialize;
use serde_json::{json, Value};
use tv_core::{Error, JobId, Result, TargetId, VersionId};
use tv_crypto::KdfParams;
use tv_engine::Vault;
use tv_queue::{Db, JobStatus};
use zeroize::Zeroizing;

pub const FFI_VERSION: u32 = 1;

struct State {
    vault: Option<Vault>,
    db_path: Option<PathBuf>,
}

fn state() -> &'static Mutex<State> {
    static S: OnceLock<Mutex<State>> = OnceLock::new();
    S.get_or_init(|| {
        Mutex::new(State {
            vault: None,
            db_path: None,
        })
    })
}

fn stop_flag() -> &'static Arc<AtomicBool> {
    static F: OnceLock<Arc<AtomicBool>> = OnceLock::new();
    F.get_or_init(|| Arc::new(AtomicBool::new(false)))
}

#[derive(Deserialize)]
struct Request {
    cmd: String,
    #[serde(default)]
    args: Value,
}

fn arg_str<'a>(a: &'a Value, k: &str) -> Result<&'a str> {
    a.get(k)
        .and_then(Value::as_str)
        .ok_or_else(|| Error::InvalidInput(format!("missing string argument `{k}`")))
}

fn arg_u64(a: &Value, k: &str, default: u64) -> u64 {
    a.get(k).and_then(Value::as_u64).unwrap_or(default)
}

fn password(a: &Value) -> Result<Zeroizing<Vec<u8>>> {
    let p = arg_str(a, "password")?;
    if p.is_empty() {
        return Err(Error::InvalidInput("empty password".into()));
    }
    Ok(Zeroizing::new(p.as_bytes().to_vec()))
}

fn kdf(a: &Value) -> (KdfParams, bool) {
    // Hidden switch for automated tests only.
    if a.get("insecure_test_kdf").and_then(Value::as_bool) == Some(true) {
        (KdfParams::INSECURE_TEST_ONLY, true)
    } else {
        (KdfParams::DEFAULT, false)
    }
}

fn with_vault<T>(f: impl FnOnce(&mut Vault) -> Result<T>) -> Result<T> {
    let mut g = state().lock().unwrap_or_else(|p| p.into_inner());
    let v = g
        .vault
        .as_mut()
        .ok_or_else(|| Error::InvalidInput("vault is locked".into()))?;
    f(v)
}

fn install(v: Vault, db: &Path) {
    let mut v = v;
    v.set_stop_flag(stop_flag().clone());
    let mut g = state().lock().unwrap_or_else(|p| p.into_inner());
    g.vault = Some(v);
    g.db_path = Some(db.to_path_buf());
}

fn read_db(a: &Value) -> Result<Db> {
    let p = match a.get("db").and_then(Value::as_str) {
        Some(p) => PathBuf::from(p),
        None => state()
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .db_path
            .clone()
            .ok_or_else(|| Error::InvalidInput("missing `db`".into()))?,
    };
    Db::open(&p)
}

fn dispatch(req: Request) -> Result<Value> {
    let a = &req.args;
    match req.cmd.as_str() {
        "info" => Ok(json!({
            "ffi_version": FFI_VERSION,
            "protocol_version": tv_core::protocol::PROTOCOL_VERSION,
            "crate_version": env!("CARGO_PKG_VERSION"),
        })),

        "vault_exists" => {
            let p = PathBuf::from(arg_str(a, "db")?);
            if !p.exists() {
                return Ok(json!(false));
            }
            Ok(json!(Db::open(&p)?.vault()?.is_some()))
        }

        "target_has_vault" => Ok(json!(Path::new(arg_str(a, "path")?)
            .join("vault.tvk")
            .is_file())),

        // Create a new vault and register the first destination.
        "create_vault" => {
            let db = PathBuf::from(arg_str(a, "db")?);
            let pw = password(a)?;
            let (params, weak) = kdf(a);
            let mut v = Vault::init(&db, &pw, params, weak)?;
            let tid = v.add_local_target(
                a.get("target_name")
                    .and_then(Value::as_str)
                    .unwrap_or("Destination"),
                Path::new(arg_str(a, "target_path")?),
                "local",
                arg_u64(a, "chunk_kib", 8192) * 1024,
            )?;
            let vid = v.vault_id();
            install(v, &db);
            Ok(json!({ "vault_id": vid.to_string(), "target_id": tid.to_string() }))
        }

        // Join a vault that already exists on a destination (e.g. created by the PC).
        "join_vault" => {
            let db = PathBuf::from(arg_str(a, "db")?);
            let target = PathBuf::from(arg_str(a, "target_path")?);
            let header = std::fs::read(target.join("vault.tvk"))?;
            let pw = password(a)?;
            let (_, weak) = kdf(a);
            let mut v = Vault::join(&db, &header, &pw, weak)?;
            let tid = v.add_local_target(
                a.get("target_name")
                    .and_then(Value::as_str)
                    .unwrap_or("Destination"),
                &target,
                "local",
                arg_u64(a, "chunk_kib", 8192) * 1024,
            )?;
            let vid = v.vault_id();
            install(v, &db);
            Ok(json!({ "vault_id": vid.to_string(), "target_id": tid.to_string() }))
        }

        "unlock" => {
            let db = PathBuf::from(arg_str(a, "db")?);
            {
                let mut g = state().lock().unwrap_or_else(|p| p.into_inner());
                g.vault = None; // releases the lock file before re-opening
            }
            let pw = password(a)?;
            let (_, weak) = kdf(a);
            let v = Vault::unlock(&db, &pw, weak)?;
            let vid = v.vault_id();
            install(v, &db);
            Ok(json!({ "vault_id": vid.to_string() }))
        }

        "lock" => {
            state().lock().unwrap_or_else(|p| p.into_inner()).vault = None;
            Ok(json!(true))
        }

        "is_unlocked" => Ok(json!(state()
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .vault
            .is_some())),

        "targets" => {
            let db = read_db(a)?;
            let ts: Vec<Value> = db
                .targets(false)?
                .into_iter()
                .map(|t| {
                    let path = serde_json::from_str::<Value>(&t.config_json)
                        .ok()
                        .and_then(|c| c.get("path").cloned());
                    json!({ "id": t.id.to_string(), "type": t.kind, "name": t.name, "path": path,
                            "chunk_size": t.chunk_size, "enabled": t.enabled })
                })
                .collect();
            Ok(json!(ts))
        }

        "set_target_path" => {
            let id = TargetId::parse(arg_str(a, "target_id")?)?;
            let p = PathBuf::from(arg_str(a, "path")?);
            with_vault(|v| v.set_target_path(&id, &p))?;
            Ok(json!(true))
        }

        "target_health" => {
            let id = TargetId::parse(arg_str(a, "target_id")?)?;
            let db = read_db(a)?;
            let t = db.target(&id)?;
            let path = serde_json::from_str::<Value>(&t.config_json)
                .ok()
                .and_then(|c| c.get("path").and_then(Value::as_str).map(PathBuf::from))
                .ok_or_else(|| Error::Corrupt("target has no path".into()))?;
            let marker = path.join("televault-target.json").is_file();
            let free = if marker { free_bytes(&path) } else { None };
            Ok(json!({ "available": marker, "free_bytes": free }))
        }

        "targets_health" => {
            let list = with_vault(|v| v.targets_health())?;
            Ok(json!(list
                .into_iter()
                .map(|(t, h)| {
                    let path = serde_json::from_str::<Value>(&t.config_json).ok().and_then(|c| c.get("path").cloned());
                    json!({ "id": t.id.to_string(), "type": t.kind, "name": t.name, "path": path,
                            "available": h.available, "free_bytes": h.free_bytes, "message": h.message })
                })
                .collect::<Vec<_>>()))
        }

        "scan" => {
            let dir = PathBuf::from(arg_str(a, "dir")?);
            Ok(serde_json::to_value(with_vault(|v| v.scan(&dir))?).unwrap())
        }

        "run" => {
            stop_flag().store(false, Ordering::SeqCst);
            Ok(serde_json::to_value(with_vault(|v| v.run_pending())?).unwrap())
        }

        // Mobile: back up specific exported originals living under `root`.
        "backup_files" => {
            stop_flag().store(false, Ordering::SeqCst);
            let root = PathBuf::from(arg_str(a, "root")?);
            let paths: Vec<PathBuf> = a
                .get("paths")
                .and_then(Value::as_array)
                .ok_or_else(|| Error::InvalidInput("missing `paths`".into()))?
                .iter()
                .filter_map(|p| p.as_str().map(PathBuf::from))
                .collect();
            Ok(serde_json::to_value(with_vault(|v| v.backup_paths(&root, &paths))?).unwrap())
        }

        "stop" => {
            stop_flag().store(true, Ordering::SeqCst);
            Ok(json!(true))
        }

        "dashboard" => Ok(serde_json::to_value(read_db(a)?.dashboard()?).unwrap()),

        "versions" => {
            let db = read_db(a)?;
            let list = db.version_list(
                arg_u64(a, "limit", 100).min(1000) as u32,
                arg_u64(a, "offset", 0) as u32,
                a.get("search")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty()),
            )?;
            Ok(serde_json::to_value(list).unwrap())
        }

        "jobs" => {
            let db = read_db(a)?;
            let jobs: Vec<Value> = db
                .backup_jobs()?
                .into_iter()
                .rev()
                .take(arg_u64(a, "limit", 200) as usize)
                .map(|j| {
                    json!({ "id": j.id.to_string(), "version_id": j.version_id.to_string(),
                            "target_id": j.target_id.to_string(), "status": j.status.as_str(),
                            "chunks_done": j.chunks_done, "chunks_total": j.chunks_total,
                            "attempts": j.attempts, "error_code": j.error_code, "updated_at": j.updated_at })
                })
                .collect();
            Ok(json!(jobs))
        }

        "retry_failed" => {
            let mut db = read_db(a)?;
            let mut n = 0;
            for j in db.backup_jobs()? {
                if matches!(j.status, JobStatus::Failed | JobStatus::Paused) {
                    tv_engine::control::retry(&mut db, &j.id)?;
                    n += 1;
                }
            }
            Ok(json!(n))
        }

        "restore" => {
            let vid = VersionId::parse(arg_str(a, "version_id")?)?;
            let out = PathBuf::from(arg_str(a, "out_dir")?);
            let (job, r) = with_vault(|v| v.restore(&vid, &out))?;
            let f = r?;
            Ok(
                json!({ "path": f.path, "size": f.size, "sha256": f.sha256, "job_id": job.to_string() }),
            )
        }

        "import_catalog" => {
            let id = TargetId::parse(arg_str(a, "target_id")?)?;
            Ok(serde_json::to_value(with_vault(|v| v.import_catalog(&id))?).unwrap())
        }

        "tg_available" => Ok(json!(telegram_available())),

        cmd if cmd.starts_with("tg_") => telegram::dispatch(cmd, a),

        "restore_resume" => {
            let job = JobId::parse(arg_str(a, "job_id")?)?;
            let f = with_vault(|v| v.run_restore_job(&job))?;
            Ok(
                json!({ "path": f.path, "size": f.size, "sha256": f.sha256, "job_id": job.to_string() }),
            )
        }

        other => Err(Error::InvalidInput(format!("unknown command `{other}`"))),
    }
}

fn telegram_available() -> bool {
    #[cfg(feature = "telegram")]
    {
        tv_telegram::TdClient::available()
    }
    #[cfg(not(feature = "telegram"))]
    {
        false
    }
}

#[cfg(not(feature = "telegram"))]
mod telegram {
    use super::*;
    pub fn dispatch(_cmd: &str, _a: &Value) -> Result<Value> {
        Err(Error::storage(
            tv_core::StorageErrorKind::Unavailable,
            "Telegram is not available in this build",
        ))
    }
}

#[cfg(feature = "telegram")]
mod telegram;

fn free_bytes(p: &Path) -> Option<u64> {
    fs2::available_space(p).ok()
}

/// Run a JSON request and return a JSON response. Never panics across the
/// boundary; never returns NULL.
pub fn call_json(request: &str) -> String {
    let result = std::panic::catch_unwind(|| {
        let req: Request = serde_json::from_str(request)
            .map_err(|e| Error::InvalidInput(format!("bad request json: {e}")))?;
        dispatch(req)
    });
    let v = match result {
        Ok(Ok(data)) => json!({ "ok": true, "data": data }),
        Ok(Err(e)) => json!({ "ok": false, "code": e.code().as_str(), "message": e.to_string() }),
        Err(_) => json!({ "ok": false, "code": "INTERNAL", "message": "internal error" }),
    };
    v.to_string()
}

/// # Safety
/// `request` must be a valid NUL-terminated UTF-8 string. The returned
/// pointer must be released with [`tv_string_free`].
#[no_mangle]
pub unsafe extern "C" fn tv_call(request: *const c_char) -> *mut c_char {
    let out = if request.is_null() {
        json!({ "ok": false, "code": "INVALID_INPUT", "message": "null request" }).to_string()
    } else {
        match CStr::from_ptr(request).to_str() {
            Ok(s) => call_json(s),
            Err(_) => {
                json!({ "ok": false, "code": "INVALID_INPUT", "message": "request is not UTF-8" })
                    .to_string()
            }
        }
    };
    CString::new(out)
        .unwrap_or_else(|_| CString::new("{\"ok\":false,\"code\":\"INTERNAL\"}").unwrap())
        .into_raw()
}

/// # Safety
/// `s` must come from [`tv_call`] and be freed exactly once.
#[no_mangle]
pub unsafe extern "C" fn tv_string_free(s: *mut c_char) {
    if !s.is_null() {
        drop(CString::from_raw(s));
    }
}

/// Ask running jobs to stop at the next chunk boundary. Safe from any thread.
#[no_mangle]
pub extern "C" fn tv_request_stop() {
    stop_flag().store(true, Ordering::SeqCst);
}

#[cfg(test)]
mod tests;

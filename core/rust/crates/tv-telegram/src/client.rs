//! Minimal, thread-safe wrapper over TDLib's JSON client.
//!
//! One receiver thread per process calls `td_receive` (TDLib allows only one)
//! and dispatches responses (matched by `@extra`) and the updates TeleVault
//! needs (authorization state, connection state, message-send results).

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tv_core::{Error, Result, StorageErrorKind as K};

#[cfg(feature = "tdjson")]
mod ffi {
    use std::os::raw::{c_char, c_int};
    extern "C" {
        pub fn td_create_client_id() -> c_int;
        pub fn td_send(client_id: c_int, request: *const c_char);
        pub fn td_receive(timeout: f64) -> *const c_char;
        pub fn td_execute(request: *const c_char) -> *const c_char;
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AuthState {
    Starting,
    WaitParameters,
    WaitPhone,
    WaitCode { code_type: String },
    WaitPassword { hint: String },
    WaitEmail,
    WaitEmailCode,
    WaitRegistration,
    WaitOtherDevice { link: String },
    Ready,
    LoggingOut,
    Closing,
    Closed,
    Other(String),
}

impl AuthState {
    pub fn from_json(v: &Value) -> Self {
        match v["@type"].as_str().unwrap_or("") {
            "authorizationStateWaitTdlibParameters" => Self::WaitParameters,
            "authorizationStateWaitPhoneNumber" => Self::WaitPhone,
            "authorizationStateWaitCode" => Self::WaitCode {
                code_type: v["code_info"]["type"]["@type"]
                    .as_str()
                    .unwrap_or("")
                    .to_string(),
            },
            "authorizationStateWaitPassword" => Self::WaitPassword {
                hint: v["password_hint"].as_str().unwrap_or("").to_string(),
            },
            "authorizationStateWaitEmailAddress" => Self::WaitEmail,
            "authorizationStateWaitEmailCode" => Self::WaitEmailCode,
            "authorizationStateWaitRegistration" => Self::WaitRegistration,
            "authorizationStateWaitOtherDeviceConfirmation" => Self::WaitOtherDevice {
                link: v["link"].as_str().unwrap_or("").to_string(),
            },
            "authorizationStateReady" => Self::Ready,
            "authorizationStateLoggingOut" => Self::LoggingOut,
            "authorizationStateClosing" => Self::Closing,
            "authorizationStateClosed" => Self::Closed,
            "" => Self::Starting,
            other => Self::Other(other.to_string()),
        }
    }

    /// Short stable name for the app UI.
    pub fn name(&self) -> &'static str {
        match self {
            Self::Starting => "starting",
            Self::WaitParameters => "wait_parameters",
            Self::WaitPhone => "wait_phone",
            Self::WaitCode { .. } => "wait_code",
            Self::WaitPassword { .. } => "wait_password",
            Self::WaitEmail => "wait_email",
            Self::WaitEmailCode => "wait_email_code",
            Self::WaitRegistration => "wait_registration",
            Self::WaitOtherDevice { .. } => "wait_other_device",
            Self::Ready => "ready",
            Self::LoggingOut => "logging_out",
            Self::Closing => "closing",
            Self::Closed => "closed",
            Self::Other(_) => "other",
        }
    }
}

#[derive(Default)]
struct Shared {
    responses: HashMap<String, Value>,
    sends: HashMap<i64, std::result::Result<Value, Value>>,
    auth: Value,
    connection: String,
}

pub struct TdClient {
    id: i32,
    st: Mutex<Shared>,
    cv: Condvar,
    next: AtomicU64,
}

/// Map a TDLib `error` object to a TeleVault storage error.
pub fn map_td_error(e: &Value) -> Error {
    let code = e["code"].as_i64().unwrap_or(0);
    let msg = e["message"].as_str().unwrap_or("").to_string();
    let kind = if code == 429 || msg.contains("FLOOD_WAIT") || msg.contains("Too Many Requests") {
        K::RateLimited
    } else if msg.contains("not found")
        || msg.contains("MESSAGE_ID_INVALID")
        || msg.contains("Chat not found")
    {
        K::NotFound
    } else if code == 401 || msg.contains("Unauthorized") {
        K::Unavailable
    } else if msg.contains("FILE_PARTS_INVALID")
        || msg.contains("too big")
        || msg.contains("FILE_TOO_BIG")
    {
        K::TooLarge
    } else {
        K::Other
    };
    Error::storage(kind, format!("Telegram {code}: {msg}"))
}

#[cfg(feature = "tdjson")]
fn registry() -> &'static Mutex<HashMap<i32, Arc<TdClient>>> {
    static R: OnceLock<Mutex<HashMap<i32, Arc<TdClient>>>> = OnceLock::new();
    R.get_or_init(|| Mutex::new(HashMap::new()))
}

fn current() -> &'static Mutex<Option<Arc<TdClient>>> {
    static C: OnceLock<Mutex<Option<Arc<TdClient>>>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(None))
}

impl TdClient {
    /// Whether this build contains TDLib.
    pub fn available() -> bool {
        cfg!(feature = "tdjson")
    }

    /// The process-wide client, if one was started.
    pub fn existing() -> Option<Arc<TdClient>> {
        current().lock().unwrap().clone()
    }

    /// Get the process-wide client, creating it (and the receiver thread) on
    /// first use, or after a previous client reached `Closed` (log out).
    pub fn global() -> Result<Arc<TdClient>> {
        let mut cur = current().lock().unwrap();
        if let Some(c) = cur.as_ref() {
            if c.auth_state() != AuthState::Closed {
                return Ok(c.clone());
            }
        }
        let c = Self::create()?;
        *cur = Some(c.clone());
        Ok(c)
    }

    #[cfg(not(feature = "tdjson"))]
    fn create() -> Result<Arc<TdClient>> {
        Err(Error::storage(
            K::Unavailable,
            "Telegram (TDLib) is not available in this build",
        ))
    }

    #[cfg(feature = "tdjson")]
    fn create() -> Result<Arc<TdClient>> {
        static RECEIVER: OnceLock<()> = OnceLock::new();
        execute(&json!({"@type": "setLogVerbosityLevel", "new_verbosity_level": 1}));
        let id = unsafe { ffi::td_create_client_id() };
        let c = Arc::new(TdClient {
            id,
            st: Mutex::new(Shared::default()),
            cv: Condvar::new(),
            next: AtomicU64::new(1),
        });
        registry().lock().unwrap().insert(id, c.clone());
        RECEIVER.get_or_init(|| {
            std::thread::Builder::new()
                .name("tdlib-receive".into())
                .spawn(receive_loop)
                .expect("spawn tdlib receiver");
        });
        // Any request starts the client; the first update is the auth state.
        c.send_raw(json!({"@type": "getOption", "name": "version", "@extra": "boot"}));
        Ok(c)
    }

    fn send_raw(&self, v: Value) {
        #[cfg(feature = "tdjson")]
        {
            let s = std::ffi::CString::new(v.to_string()).expect("json has no NUL");
            unsafe { ffi::td_send(self.id, s.as_ptr()) };
        }
        #[cfg(not(feature = "tdjson"))]
        {
            let _ = (v, self.id);
        }
    }

    #[cfg_attr(not(feature = "tdjson"), allow(dead_code))]
    fn handle(&self, v: Value) {
        let mut st = self.st.lock().unwrap();
        if let Some(extra) = v.get("@extra").and_then(Value::as_str) {
            st.responses.insert(extra.to_string(), v);
        } else {
            match v["@type"].as_str().unwrap_or("") {
                "updateAuthorizationState" => st.auth = v["authorization_state"].clone(),
                "updateConnectionState" => {
                    st.connection = v["state"]["@type"].as_str().unwrap_or("").to_string();
                }
                "updateMessageSendSucceeded" => {
                    if let Some(old) = v["old_message_id"].as_i64() {
                        st.sends.insert(old, Ok(v["message"].clone()));
                    }
                }
                "updateMessageSendFailed" => {
                    if let Some(old) = v["old_message_id"].as_i64() {
                        st.sends.insert(old, Err(v["error"].clone()));
                    }
                }
                _ => return,
            }
        }
        drop(st);
        self.cv.notify_all();
    }

    /// Send a request and wait for its response. TDLib `error` objects are
    /// returned as typed storage errors.
    pub fn request(&self, mut q: Value, timeout: Duration) -> Result<Value> {
        let extra = format!("r{}", self.next.fetch_add(1, Ordering::SeqCst));
        q["@extra"] = Value::String(extra.clone());
        self.send_raw(q);
        let deadline = Instant::now() + timeout;
        let mut st = self.st.lock().unwrap();
        loop {
            if let Some(v) = st.responses.remove(&extra) {
                drop(st);
                if v["@type"] == "error" {
                    return Err(map_td_error(&v));
                }
                return Ok(v);
            }
            let now = Instant::now();
            if now >= deadline {
                return Err(Error::storage(
                    K::Unavailable,
                    "Telegram did not answer in time",
                ));
            }
            st = self.cv.wait_timeout(st, deadline - now).unwrap().0;
        }
    }

    /// Wait until a sent message (by its temporary id) is confirmed by the server.
    pub fn wait_send(&self, old_message_id: i64, timeout: Duration) -> Result<Value> {
        let deadline = Instant::now() + timeout;
        let mut st = self.st.lock().unwrap();
        loop {
            if let Some(r) = st.sends.remove(&old_message_id) {
                return r.map_err(|e| map_td_error(&e));
            }
            let now = Instant::now();
            if now >= deadline {
                return Err(Error::storage(
                    K::Unavailable,
                    "upload to Telegram timed out",
                ));
            }
            st = self.cv.wait_timeout(st, deadline - now).unwrap().0;
        }
    }

    pub fn auth_state(&self) -> AuthState {
        AuthState::from_json(&self.st.lock().unwrap().auth)
    }

    /// Wait (bounded) until the auth state differs from `from`.
    pub fn wait_auth_change(&self, from: &AuthState, timeout: Duration) -> AuthState {
        let deadline = Instant::now() + timeout;
        let mut st = self.st.lock().unwrap();
        loop {
            let s = AuthState::from_json(&st.auth);
            if &s != from {
                return s;
            }
            let now = Instant::now();
            if now >= deadline {
                return s;
            }
            st = self.cv.wait_timeout(st, deadline - now).unwrap().0;
        }
    }

    pub fn connection_state(&self) -> String {
        self.st.lock().unwrap().connection.clone()
    }

    /// Provide TDLib parameters (once per client). `db_key` encrypts TDLib's
    /// local session database; the app keeps it in the OS keychain.
    pub fn start(
        &self,
        api_id: i32,
        api_hash: &str,
        dir: &str,
        db_key: &[u8],
        device_model: &str,
    ) -> Result<AuthState> {
        let s = self.wait_auth_change(&AuthState::Starting, Duration::from_secs(10));
        if s != AuthState::WaitParameters {
            return Ok(s);
        }
        use base64::Engine;
        let key = base64::engine::general_purpose::STANDARD.encode(db_key);
        self.request(
            json!({
                "@type": "setTdlibParameters",
                "use_test_dc": false,
                "database_directory": format!("{dir}/db"),
                "files_directory": format!("{dir}/files"),
                "database_encryption_key": key,
                "use_file_database": true,
                "use_chat_info_database": true,
                "use_message_database": false,
                "use_secret_chats": false,
                "api_id": api_id,
                "api_hash": api_hash,
                "system_language_code": "en",
                "device_model": device_model,
                "system_version": "",
                "application_version": env!("CARGO_PKG_VERSION"),
            }),
            Duration::from_secs(30),
        )?;
        Ok(self.wait_auth_change(&AuthState::WaitParameters, Duration::from_secs(15)))
    }
}

#[cfg(feature = "tdjson")]
fn receive_loop() {
    loop {
        let p = unsafe { ffi::td_receive(2.0) };
        if p.is_null() {
            continue;
        }
        let s = unsafe { std::ffi::CStr::from_ptr(p) }
            .to_string_lossy()
            .into_owned();
        let Ok(v) = serde_json::from_str::<Value>(&s) else {
            continue;
        };
        let id = v["@client_id"].as_i64().unwrap_or(-1) as i32;
        let c = registry().lock().unwrap().get(&id).cloned();
        if let Some(c) = c {
            c.handle(v);
        }
    }
}

/// Synchronous TDLib call (only for requests TDLib marks as synchronous).
pub fn execute(q: &Value) -> Option<Value> {
    #[cfg(feature = "tdjson")]
    {
        let s = std::ffi::CString::new(q.to_string()).ok()?;
        let p = unsafe { ffi::td_execute(s.as_ptr()) };
        if p.is_null() {
            return None;
        }
        let out = unsafe { std::ffi::CStr::from_ptr(p) }
            .to_string_lossy()
            .into_owned();
        serde_json::from_str(&out).ok()
    }
    #[cfg(not(feature = "tdjson"))]
    {
        let _ = q;
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auth_state_parsing() {
        assert_eq!(
            AuthState::from_json(&json!({"@type": "authorizationStateReady"})),
            AuthState::Ready
        );
        assert_eq!(
            AuthState::from_json(
                &json!({"@type": "authorizationStateWaitPassword", "password_hint": "cat"})
            ),
            AuthState::WaitPassword { hint: "cat".into() }
        );
        assert_eq!(AuthState::from_json(&Value::Null), AuthState::Starting);
        assert_eq!(AuthState::WaitPhone.name(), "wait_phone");
    }

    #[test]
    fn error_mapping() {
        let e = map_td_error(
            &json!({"@type": "error", "code": 429, "message": "Too Many Requests: retry after 7"}),
        );
        assert_eq!(e.code(), tv_core::ErrorCode::StorageRateLimited);
        let e =
            map_td_error(&json!({"@type": "error", "code": 400, "message": "Message not found"}));
        assert_eq!(e.code(), tv_core::ErrorCode::StorageNotFound);
        let e = map_td_error(&json!({"@type": "error", "code": 400, "message": "FILE_TOO_BIG"}));
        assert_eq!(e.code(), tv_core::ErrorCode::StorageTooLarge);
    }

    #[cfg(not(feature = "tdjson"))]
    #[test]
    fn unavailable_without_tdlib() {
        assert!(!TdClient::available());
        assert!(TdClient::global().is_err());
    }
}

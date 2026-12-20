//! Runs only with a real TDLib: TDJSON_LIB_DIR=/path cargo test -p tv-telegram --features tdjson -- --ignored
//! (uses the public sample api_id from TDLib's own examples; offline steps only)
#![cfg(feature = "tdjson")]

use serde_json::json;
use std::time::Duration;
use tv_telegram::{execute, AuthState, TdClient};

#[test]
#[ignore]
fn tdlib_starts_and_reaches_phone_number_step() {
    // Offline-capable synchronous call proves the JSON bridge works.
    let r = execute(&json!({"@type": "getTextEntities", "text": "tvbackup @televault #tvvault"})).unwrap();
    assert_eq!(r["@type"], "textEntities", "{r}");

    let dir = tempfile::tempdir().unwrap();
    let c = TdClient::global().unwrap();
    let s = c
        .start(94575, "a3406de8d171bb422bb6ddf3bbd800e2", dir.path().to_str().unwrap(), &[7u8; 32], "TeleVault test")
        .unwrap();
    // With parameters accepted, TDLib asks for the phone number (no network needed for this step).
    assert_eq!(s, AuthState::WaitPhone, "state: {s:?}");
    // A request/response round-trip through the receiver thread.
    let v = c.request(json!({"@type": "getOption", "name": "version"}), Duration::from_secs(10)).unwrap();
    assert_eq!(v["@type"], "optionValueString");
    assert!(v["value"].as_str().unwrap().starts_with("1.8."));
    // Shut TDLib down cleanly before the process exits.
    let _ = c.request(json!({"@type": "close"}), Duration::from_secs(10));
    let st = c.wait_auth_change(&AuthState::WaitPhone, Duration::from_secs(10));
    let st = if st == AuthState::Closing { c.wait_auth_change(&AuthState::Closing, Duration::from_secs(10)) } else { st };
    assert_eq!(st, AuthState::Closed);
}

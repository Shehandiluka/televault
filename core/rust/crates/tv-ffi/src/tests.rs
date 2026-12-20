use super::*;
use std::ffi::CString;

fn call(v: Value) -> Value {
    let req = CString::new(v.to_string()).unwrap();
    unsafe {
        let p = tv_call(req.as_ptr());
        let s = CStr::from_ptr(p).to_str().unwrap().to_string();
        tv_string_free(p);
        serde_json::from_str(&s).unwrap()
    }
}

fn ok(v: Value) -> Value {
    assert_eq!(v["ok"], true, "{v}");
    v["data"].clone()
}

// The FFI keeps process-global state, so the whole mobile flow is one test.
#[test]
fn mobile_flow_through_c_abi() {
    let d = tempfile::tempdir().unwrap();
    let db = d.path().join("app/tv.db");
    std::fs::create_dir_all(db.parent().unwrap()).unwrap();
    let dest = d.path().join("SSD/TeleVault");
    let staging = d.path().join("staging");
    let asset_dir = staging.join("asset-1");
    std::fs::create_dir_all(&asset_dir).unwrap();
    let photo: Vec<u8> = (0..300_000u32).map(|i| (i * 7 % 251) as u8).collect();
    std::fs::write(asset_dir.join("IMG_0001.HEIC"), &photo).unwrap();

    assert_eq!(ok(call(json!({"cmd": "info"})))["ffi_version"], 1);
    assert_eq!(
        ok(call(json!({"cmd": "vault_exists", "args": {"db": db}}))),
        false
    );
    let bad = call(json!({"cmd": "nope"}));
    assert_eq!(bad["code"], "INVALID_INPUT");
    assert_eq!(
        call(json!({"cmd": "scan", "args": {"dir": staging}}))["message"],
        "invalid input: vault is locked"
    );

    let created = ok(call(json!({"cmd": "create_vault", "args": {
        "db": db, "password": "phone password 1", "target_path": dest, "target_name": "SSD",
        "chunk_kib": 64, "insecure_test_kdf": true}})));
    let target_id = created["target_id"].as_str().unwrap().to_string();
    assert_eq!(
        ok(call(
            json!({"cmd": "target_has_vault", "args": {"path": dest}})
        )),
        true
    );

    let st = ok(call(
        json!({"cmd": "backup_files", "args": {"root": staging, "paths": [asset_dir.join("IMG_0001.HEIC")]}}),
    ));
    assert_eq!(st[0]["backed_up"], true, "{st}");
    let dash = ok(call(json!({"cmd": "dashboard", "args": {"db": db}})));
    assert_eq!(dash["photos_backed_up"], 1);
    assert!(dash["last_backup_at"].is_string());

    // Re-exporting the same original is not uploaded again.
    let st = ok(call(
        json!({"cmd": "backup_files", "args": {"root": staging, "paths": [asset_dir.join("IMG_0001.HEIC")]}}),
    ));
    assert_eq!(st[0]["backed_up"], true);

    // Lock / wrong password / unlock.
    ok(call(json!({"cmd": "lock"})));
    let w = call(
        json!({"cmd": "unlock", "args": {"db": db, "password": "wrong password", "insecure_test_kdf": true}}),
    );
    assert_eq!(w["code"], "WRONG_PASSWORD");
    ok(call(
        json!({"cmd": "unlock", "args": {"db": db, "password": "phone password 1", "insecure_test_kdf": true}}),
    ));

    // Destination moved (new mount path) -> update and keep working.
    let moved = d.path().join("SSD2/TeleVault");
    std::fs::create_dir_all(moved.parent().unwrap()).unwrap();
    std::fs::rename(&dest, &moved).unwrap();
    ok(call(
        json!({"cmd": "set_target_path", "args": {"target_id": target_id, "path": moved}}),
    ));
    assert_eq!(
        ok(call(
            json!({"cmd": "target_health", "args": {"target_id": target_id}})
        ))["available"],
        true
    );

    let th = ok(call(json!({"cmd": "targets_health"})));
    assert_eq!(th[0]["available"], true);
    assert_eq!(th[0]["type"], "local");
    assert_eq!(ok(call(json!({"cmd": "tg_available"}))), false);
    assert_eq!(call(json!({"cmd": "tg_state"}))["ok"], false);
    let versions = ok(call(json!({"cmd": "versions", "args": {"limit": 10}})));
    assert_eq!(versions[0]["name"], "IMG_0001.HEIC");
    assert_eq!(versions[0]["verified"], true);
    let out = d.path().join("Restored");
    let r = ok(call(
        json!({"cmd": "restore", "args": {"version_id": versions[0]["version_id"], "out_dir": out}}),
    ));
    assert_eq!(std::fs::read(r["path"].as_str().unwrap()).unwrap(), photo);

    // A second device joins the same vault from the destination.
    ok(call(json!({"cmd": "lock"})));
    let db2 = d.path().join("other/tv.db");
    std::fs::create_dir_all(db2.parent().unwrap()).unwrap();
    let wrong = call(
        json!({"cmd": "join_vault", "args": {"db": db2, "password": "bad password", "target_path": moved, "insecure_test_kdf": true}}),
    );
    assert_eq!(wrong["code"], "WRONG_PASSWORD");
    std::fs::remove_file(&db2).ok();
    std::fs::remove_file(db2.with_extension("lock")).ok();
    let joined = ok(call(
        json!({"cmd": "join_vault", "args": {"db": db2, "password": "phone password 1", "target_path": moved, "insecure_test_kdf": true}}),
    ));
    assert_eq!(joined["vault_id"], created["vault_id"]);
    let d2 = d.path().join("dev2");
    std::fs::create_dir_all(&d2).unwrap();
    std::fs::write(d2.join("scan.pdf"), b"second device document").unwrap();
    let st = ok(call(
        json!({"cmd": "backup_files", "args": {"root": d2, "paths": [d2.join("scan.pdf")]}}),
    ));
    assert_eq!(st[0]["backed_up"], true);
    // Both devices' files are recoverable from the shared destination.
    let rec = tv_engine::recover_from_local_target(
        &moved,
        b"phone password 1",
        &d.path().join("rec"),
        true,
    )
    .unwrap();
    assert_eq!(rec.restored.len(), 2);

    // Stop flag is reset per run and the API reports cleanly.
    tv_request_stop();
    ok(call(json!({"cmd": "run"})));
    assert!(!ok(call(json!({"cmd": "jobs", "args": {}})))
        .as_array()
        .unwrap()
        .is_empty());
}

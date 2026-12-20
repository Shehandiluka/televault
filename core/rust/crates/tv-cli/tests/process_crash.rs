//! Real process-termination tests: the `televault` binary is killed with
//! abort() at precise points (no destructors, no flushes — like a crash or
//! power cut), then re-run. Requires `--features fault-injection`.
#![cfg(feature = "fault-injection")]

use rand_core::{OsRng, RngCore};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

const PW: &str = "process test password";

fn tv(db: &Path, args: &[&str], fault: Option<&str>) -> Output {
    let mut c = Command::new(env!("CARGO_BIN_EXE_televault"));
    c.arg("--db")
        .arg(db)
        .arg("--password-stdin")
        .arg("--insecure-test-kdf")
        .args(args);
    c.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    match fault {
        Some(f) => c.env("TV_FAULT_ABORT", f),
        None => c.env_remove("TV_FAULT_ABORT"),
    };
    let mut ch = c.spawn().unwrap();
    writeln!(ch.stdin.take().unwrap(), "{PW}").unwrap();
    ch.wait_with_output().unwrap()
}

fn ok(o: Output) -> String {
    assert!(
        o.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    );
    String::from_utf8_lossy(&o.stdout).to_string()
}

fn crashed(o: &Output) {
    assert!(!o.status.success(), "process was expected to abort");
    assert!(String::from_utf8_lossy(&o.stderr).contains("[fault-injection] aborting"));
}

struct Env {
    _d: tempfile::TempDir,
    db: PathBuf,
    src: PathBuf,
    store: PathBuf,
    root: PathBuf,
}

fn setup(file_len: usize) -> (Env, Vec<u8>) {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().to_path_buf();
    let src = root.join("src");
    fs::create_dir_all(&src).unwrap();
    let mut data = vec![0u8; file_len];
    OsRng.fill_bytes(&mut data);
    fs::write(src.join("VID_9999.MP4"), &data).unwrap();
    let env = Env {
        db: root.join("tv.db"),
        src,
        store: root.join("store"),
        root,
        _d: d,
    };
    ok(tv(&env.db, &["init"], None));
    ok(tv(
        &env.db,
        &[
            "add-target",
            "--name",
            "pc",
            "--path",
            env.store.to_str().unwrap(),
            "--chunk-kib",
            "64",
        ],
        None,
    ));
    ok(tv(&env.db, &["scan", env.src.to_str().unwrap()], None));
    (env, data)
}

fn chunk_files(store: &Path) -> Vec<PathBuf> {
    fn walk(p: &Path, out: &mut Vec<PathBuf>) {
        if let Ok(rd) = fs::read_dir(p) {
            for e in rd.flatten() {
                let p = e.path();
                if p.is_dir() {
                    walk(&p, out)
                } else if p.extension().map(|x| x == "tvc").unwrap_or(false) {
                    out.push(p)
                }
            }
        }
    }
    let mut v = Vec::new();
    walk(&store.join("objects/chunks"), &mut v);
    v.sort();
    v
}

fn job_state(db: &Path) -> (String, u64) {
    let db = tv_queue::Db::open(db).unwrap();
    let j = db.backup_jobs().unwrap().remove(0);
    (j.status.as_str().to_string(), j.chunks_done)
}

fn version_id(db: &Path) -> String {
    tv_queue::Db::open(db)
        .unwrap()
        .versions()
        .unwrap()
        .remove(0)
        .id
        .to_string()
}

#[test]
fn crash_after_chunk_commits_resumes_without_reupload() {
    let (e, data) = setup(64 * 1024 * 12 + 77); // 13 chunks
    let o = tv(&e.db, &["run"], Some("chunk_committed:5"));
    crashed(&o);
    assert_eq!(
        job_state(&e.db),
        ("Uploading".into(), 5),
        "state as left by the crash"
    );
    let before: Vec<_> = chunk_files(&e.store)
        .iter()
        .map(|p| fs::metadata(p).unwrap().modified().unwrap())
        .collect();
    assert_eq!(before.len(), 5);
    std::thread::sleep(std::time::Duration::from_millis(30));

    ok(tv(&e.db, &["run"], None));
    assert_eq!(job_state(&e.db), ("Completed".into(), 13));
    let after = chunk_files(&e.store);
    assert_eq!(after.len(), 13);
    for (i, t) in before.iter().enumerate() {
        assert_eq!(
            fs::metadata(&after[i]).unwrap().modified().unwrap(),
            *t,
            "verified chunk {i} was uploaded again"
        );
    }
    let out = e.root.join("out");
    ok(tv(
        &e.db,
        &[
            "restore",
            "--version",
            &version_id(&e.db),
            "--out",
            out.to_str().unwrap(),
        ],
        None,
    ));
    assert_eq!(fs::read(out.join("VID_9999.MP4")).unwrap(), data);
}

#[test]
fn crash_between_upload_and_commit_leaves_orphan_that_is_safely_replaced() {
    let (e, data) = setup(64 * 1024 * 6);
    crashed(&tv(&e.db, &["run"], Some("chunk_put_before_commit:3")));
    // 3 objects on disk, only 2 committed
    assert_eq!(chunk_files(&e.store).len(), 3);
    assert_eq!(job_state(&e.db).1, 2);
    ok(tv(&e.db, &["run"], None));
    assert_eq!(job_state(&e.db), ("Completed".into(), 6));
    let out = e.root.join("out");
    ok(tv(
        &e.db,
        &[
            "restore",
            "--version",
            &version_id(&e.db),
            "--out",
            out.to_str().unwrap(),
        ],
        None,
    ));
    assert_eq!(fs::read(out.join("VID_9999.MP4")).unwrap(), data);
}

#[test]
fn crash_after_manifest_upload_before_completion() {
    let (e, data) = setup(64 * 1024 * 4);
    crashed(&tv(
        &e.db,
        &["run"],
        Some("manifest_stored_before_complete:1"),
    ));
    assert_eq!(job_state(&e.db).0, "Verifying");
    // Not reported as backed up after the crash.
    let st = ok(tv(&e.db, &["versions"], None));
    assert!(st.contains("0/1 targets verified"), "{st}");
    ok(tv(&e.db, &["run"], None));
    assert_eq!(job_state(&e.db).0, "Completed");
    let out = e.root.join("out");
    ok(tv(
        &e.db,
        &[
            "restore",
            "--version",
            &version_id(&e.db),
            "--out",
            out.to_str().unwrap(),
        ],
        None,
    ));
    assert_eq!(fs::read(out.join("VID_9999.MP4")).unwrap(), data);
}

#[test]
fn crash_during_restore_then_resume() {
    let (e, data) = setup(64 * 1024 * 10 + 1); // 11 chunks
    ok(tv(&e.db, &["run"], None));
    let out = e.root.join("out");
    let vid = version_id(&e.db);
    crashed(&tv(
        &e.db,
        &["restore", "--version", &vid, "--out", out.to_str().unwrap()],
        Some("restore_chunk_written:4"),
    ));
    assert!(
        !out.join("VID_9999.MP4").exists(),
        "partial restore must not appear under the final name"
    );
    let rj = tv_queue::Db::open(&e.db)
        .unwrap()
        .restore_jobs()
        .unwrap()
        .remove(0);
    assert_eq!(rj.chunks_done, 4);
    ok(tv(&e.db, &["restore-resume", &rj.id.to_string()], None));
    let rj = tv_queue::Db::open(&e.db)
        .unwrap()
        .restore_job(&rj.id)
        .unwrap();
    assert_eq!(rj.status.as_str(), "Completed");
    assert_eq!(fs::read(out.join("VID_9999.MP4")).unwrap(), data);
    // no temp files left behind
    assert_eq!(fs::read_dir(&out).unwrap().count(), 1);
}

#[test]
fn cli_recover_without_database_and_wrong_password() {
    let (e, data) = setup(64 * 1024 * 3);
    ok(tv(&e.db, &["run"], None));
    fs::remove_file(&e.db).unwrap();
    let out = e.root.join("rec");
    let mut c = Command::new(env!("CARGO_BIN_EXE_televault"));
    c.args([
        "--password-stdin",
        "--insecure-test-kdf",
        "recover",
        "--target-path",
    ])
    .arg(&e.store)
    .arg("--out")
    .arg(&out)
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
    let mut ch = c.spawn().unwrap();
    writeln!(ch.stdin.take().unwrap(), "wrong password here").unwrap();
    let o = ch.wait_with_output().unwrap();
    assert!(!o.status.success());
    assert!(String::from_utf8_lossy(&o.stderr).contains("WRONG_PASSWORD"));
    let o = tv(
        Path::new("unused.db"),
        &[
            "recover",
            "--target-path",
            e.store.to_str().unwrap(),
            "--out",
            out.to_str().unwrap(),
        ],
        None,
    );
    ok(o);
    assert_eq!(fs::read(out.join("VID_9999.MP4")).unwrap(), data);
}

#[test]
fn password_never_appears_in_output_or_database() {
    let (e, _) = setup(64 * 1024);
    let o = tv(&e.db, &["run"], None);
    let all = format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    );
    assert!(!all.contains(PW));
    let db = fs::read(&e.db).unwrap();
    assert!(!db.windows(PW.len()).any(|w| w == PW.as_bytes()));
    let hdr = fs::read(e.store.join("vault.tvk")).unwrap();
    assert!(!hdr.windows(PW.len()).any(|w| w == PW.as_bytes()));
}

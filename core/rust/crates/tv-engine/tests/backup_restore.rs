//! End-to-end tests of the Phase 1 engine against the local adapter.

mod common;
use common::*;

use std::fs;
use tv_core::{Error, ErrorCode, StorageErrorKind as K};
use tv_engine::{JobOutcome, Vault};
use tv_queue::JobStatus;
use tv_storage::testing::Faults;

#[test]
fn photo_video_document_roundtrip_byte_identical() {
    let mut e = setup(64 * KIB);
    let files = [
        ("IMG_0001.HEIC", random_bytes(300_001)),
        ("VID_0002.MOV", random_bytes(1_000_000)),
        ("Contract.pdf", random_bytes(70_000)),
    ];
    for (n, d) in &files {
        write(&e.src().join("camera").join(n), d);
    }
    let s = e.vault.scan(&e.src()).unwrap();
    assert_eq!(s.new_versions, 3);
    let r = e.vault.run_pending().unwrap();
    assert_eq!(r.completed, 3, "{r:?}");
    for (n, d) in &files {
        let v = e.version_of(n);
        let (_, res) = e.vault.restore(&v, &e.out()).unwrap();
        let f = res.unwrap();
        assert_eq!(
            f.path.file_name().unwrap().to_str().unwrap(),
            *n,
            "original filename preserved"
        );
        assert_eq!(fs::read(&f.path).unwrap(), *d, "bytes identical for {n}");
        let (req, done) = e.vault.db().version_backup_status(&v).unwrap();
        assert_eq!((req, done), (1, 1));
    }
}

#[test]
fn chunk_boundary_sizes() {
    let cs = 64 * KIB as usize;
    let mut e = setup(cs as u64);
    let sizes = [0usize, 1, cs - 1, cs, cs + 1, 2 * cs, 37 * cs + 123];
    for (i, n) in sizes.iter().enumerate() {
        write(&e.src().join(format!("f{i}.bin")), &random_bytes(*n));
    }
    e.vault.scan(&e.src()).unwrap();
    assert_eq!(
        e.vault.run_pending().unwrap().completed as usize,
        sizes.len()
    );
    for (i, n) in sizes.iter().enumerate() {
        let name = format!("f{i}.bin");
        let v = e.version_of(&name);
        let row = e.vault.db().version(&v).unwrap();
        assert_eq!(row.chunk_count, (*n as u64).div_ceil(cs as u64));
        let f = e
            .vault
            .restore(&v, &e.out().join(&name))
            .unwrap()
            .1
            .unwrap();
        assert_eq!(sha(&f.path), sha(&e.src().join(&name)));
        assert_eq!(fs::metadata(&f.path).unwrap().len() as usize, *n);
    }
}

#[test]
fn interrupted_upload_resumes_without_reuploading_verified_chunks() {
    let mut e = setup(64 * KIB);
    let data = random_bytes(64 * 1024 * 20 + 5); // 21 chunks
    write(&e.src().join("big.mp4"), &data);
    e.vault.scan(&e.src()).unwrap();
    let f = e.faulty();
    f.set(Faults {
        fail_chunk_puts_after: Some(8),
        fail_kind: Some(K::Unavailable),
        ..Default::default()
    });
    let r = e.vault.run_pending().unwrap();
    assert_eq!(r.waiting, 1);
    let job = e.vault.db().backup_jobs().unwrap().remove(0);
    assert_eq!(job.status, JobStatus::WaitingForStorage);
    assert_eq!(job.chunks_done, 8);
    assert_eq!(job.error_code.as_deref(), Some("STORAGE_UNAVAILABLE"));

    // connection comes back
    f.set(Faults::default());
    let r = e.vault.run_pending().unwrap();
    assert_eq!(r.completed, 1);
    assert_eq!(
        f.chunk_puts(),
        21,
        "exactly one successful upload per chunk — nothing re-uploaded"
    );
    let v = e.version_of("big.mp4");
    let out = e.vault.restore(&v, &e.out()).unwrap().1.unwrap();
    assert_eq!(fs::read(out.path).unwrap(), data);
}

#[test]
fn survives_engine_restart_mid_job() {
    let mut e = setup(64 * KIB);
    let data = random_bytes(64 * 1024 * 10);
    write(&e.src().join("a.mov"), &data);
    e.vault.scan(&e.src()).unwrap();
    let f = e.faulty();
    f.set(Faults {
        fail_chunk_puts_after: Some(4),
        ..Default::default()
    });
    e.vault.run_pending().unwrap();
    // Simulate the process dying while the job is marked active.
    let job = e.vault.db().backup_jobs().unwrap().remove(0).id;
    e.vault
        .db_mut()
        .transition_backup_job(&job, JobStatus::Pending, None)
        .unwrap();
    e.vault
        .db_mut()
        .transition_backup_job(&job, JobStatus::Uploading, None)
        .unwrap();
    let mut e = e.reopen(); // unlock() runs crash recovery
    assert_eq!(
        e.vault.db().backup_job(&job).unwrap().status,
        JobStatus::Pending
    );
    let before: Vec<_> = chunk_files(&e.store())
        .iter()
        .map(|p| fs::metadata(p).unwrap().modified().unwrap())
        .collect();
    assert_eq!(before.len(), 4);
    assert_eq!(e.vault.run_pending().unwrap().completed, 1);
    let after = chunk_files(&e.store());
    assert_eq!(after.len(), 10);
    for (i, t) in before.iter().enumerate() {
        assert_eq!(
            fs::metadata(&after[i]).unwrap().modified().unwrap(),
            *t,
            "chunk {i} was rewritten"
        );
    }
    let v = e.version_of("a.mov");
    assert_eq!(
        fs::read(e.vault.restore(&v, &e.out()).unwrap().1.unwrap().path).unwrap(),
        data
    );
}

#[test]
fn destination_disconnected_then_reconnected() {
    let mut e = setup(64 * KIB);
    write(&e.src().join("p.jpg"), &random_bytes(200_000));
    e.vault.scan(&e.src()).unwrap();
    // "Unplug" the drive.
    let parked = e.dir.path().join("parked");
    fs::rename(e.store(), &parked).unwrap();
    let r = e.vault.run_pending().unwrap();
    assert_eq!(r.waiting, 1);
    assert!(
        !e.store().exists(),
        "engine must not recreate the folder on the system disk"
    );
    // Still waiting while unplugged.
    assert!(matches!(e.vault.run_pending().unwrap().waiting, 1));
    // Plug back in.
    fs::rename(&parked, e.store()).unwrap();
    assert_eq!(e.vault.run_pending().unwrap().completed, 1);
}

#[test]
fn destination_full_is_reported_and_job_waits() {
    let mut e = setup(64 * KIB);
    write(&e.src().join("v.mp4"), &random_bytes(500_000));
    e.vault.scan(&e.src()).unwrap();
    let f = e.faulty();
    f.set(Faults {
        fail_chunk_puts_after: Some(2),
        fail_kind: Some(K::Full),
        ..Default::default()
    });
    e.vault.run_pending().unwrap();
    let j = e.vault.db().backup_jobs().unwrap().remove(0);
    assert_eq!(j.status, JobStatus::WaitingForStorage);
    assert_eq!(j.error_code.as_deref(), Some("STORAGE_FULL"));
    f.set(Faults::default());
    assert_eq!(e.vault.run_pending().unwrap().completed, 1);
}

#[test]
fn corruption_during_upload_is_caught_by_readback_and_retried() {
    let mut e = setup(64 * KIB);
    let data = random_bytes(64 * 1024 * 4);
    write(&e.src().join("x.bin"), &data);
    e.vault.scan(&e.src()).unwrap();
    let f = e.faulty();
    f.set(Faults {
        corrupt_chunk_indices: vec![2],
        ..Default::default()
    });
    let r = e.vault.run_pending().unwrap();
    assert_eq!(r.failed, 1);
    let j = e.vault.db().backup_jobs().unwrap().remove(0);
    assert_eq!(j.error_code.as_deref(), Some("STORAGE_CORRUPT"));
    assert_eq!(j.chunks_done, 2, "chunks before the bad one stay verified");
    // Never shown as backed up.
    assert_eq!(
        e.vault
            .db()
            .version_backup_status(&e.version_of("x.bin"))
            .unwrap()
            .1,
        0
    );
    f.set(Faults::default());
    e.vault
        .db()
        .conn()
        .execute(
            "UPDATE backup_jobs SET next_retry_at='2000-01-01T00:00:00.000Z'",
            [],
        )
        .unwrap();
    assert_eq!(e.vault.run_pending().unwrap().completed, 1);
}

#[test]
fn corrupted_missing_and_reordered_chunks_are_detected_on_restore() {
    let mut e = setup(64 * KIB);
    let data = random_bytes(64 * 1024 * 6);
    write(&e.src().join("doc.pdf"), &data);
    e.vault.scan(&e.src()).unwrap();
    e.vault.run_pending().unwrap();
    let v = e.version_of("doc.pdf");
    let chunks = chunk_files(&e.store());
    assert_eq!(chunks.len(), 6);

    // 1. bit flip
    let orig = fs::read(&chunks[3]).unwrap();
    let mut bad = orig.clone();
    bad[100] ^= 1;
    fs::write(&chunks[3], &bad).unwrap();
    let (_, r) = e.vault.restore(&v, &e.out().join("1")).unwrap();
    assert_eq!(r.err().unwrap().code(), ErrorCode::IntegrityFailed);
    assert!(
        fs::read_dir(e.out().join("1")).unwrap().all(|f| f
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".televault-restore-")),
        "no final file"
    );
    fs::write(&chunks[3], &orig).unwrap();

    // 2. wrong ordering: swap two equal-length chunk objects
    let a = fs::read(&chunks[1]).unwrap();
    let b = fs::read(&chunks[2]).unwrap();
    fs::write(&chunks[1], &b).unwrap();
    fs::write(&chunks[2], &a).unwrap();
    let (_, r) = e.vault.restore(&v, &e.out().join("2")).unwrap();
    assert!(r.is_err());
    fs::write(&chunks[1], &a).unwrap();
    fs::write(&chunks[2], &b).unwrap();

    // 3. missing chunk
    let c5 = fs::read(&chunks[5]).unwrap();
    fs::remove_file(&chunks[5]).unwrap();
    let (_, r) = e.vault.restore(&v, &e.out().join("3")).unwrap();
    assert_eq!(r.err().unwrap().code(), ErrorCode::StorageNotFound);
    fs::write(&chunks[5], &c5).unwrap();

    // and once repaired, the interrupted restore job resumes and succeeds
    let (_, r) = e.vault.restore(&v, &e.out().join("4")).unwrap();
    assert_eq!(fs::read(r.unwrap().path).unwrap(), data);
}

#[test]
fn final_verification_detects_bad_copy_and_reuploads_only_that_chunk() {
    let mut e = setup(64 * KIB);
    let data = random_bytes(64 * 1024 * 3);
    write(&e.src().join("y.bin"), &data);
    e.vault.scan(&e.src()).unwrap();
    let f = e.faulty();
    // The first read during end-to-end verification returns damaged bytes.
    f.set(Faults {
        corrupt_next_gets: 1,
        ..Default::default()
    });
    assert_eq!(e.vault.run_pending().unwrap().completed, 1);
    assert_eq!(
        f.chunk_puts(),
        4,
        "3 chunks + 1 re-upload of the chunk that failed verification"
    );
    let job = e.vault.db().backup_jobs().unwrap().remove(0).id;
    let ev = e.vault.db().job_events(&job).unwrap();
    assert!(ev
        .iter()
        .any(|(from, to, _)| from.as_deref() == Some("Verifying") && to == "Uploading"));
    let v = e.version_of("y.bin");
    assert_eq!(
        fs::read(e.vault.restore(&v, &e.out()).unwrap().1.unwrap().path).unwrap(),
        data
    );
}

#[test]
fn duplicate_content_is_stored_once_and_both_names_restore() {
    let mut e = setup(64 * KIB);
    let data = random_bytes(300_000);
    write(&e.src().join("a/IMG_1.jpg"), &data);
    write(&e.src().join("b/IMG_1 copy.jpg"), &data);
    let s = e.vault.scan(&e.src()).unwrap();
    assert_eq!((s.new_versions, s.deduplicated), (2, 1));
    e.vault.run_pending().unwrap();
    assert_eq!(chunk_files(&e.store()).len(), 5, "content stored once");
    for n in ["IMG_1.jpg", "IMG_1 copy.jpg"] {
        let v = e.version_of(n);
        assert_eq!(e.vault.db().version_backup_status(&v).unwrap(), (1, 1));
        let f = e.vault.restore(&v, &e.out()).unwrap().1.unwrap();
        assert_eq!(f.path.file_name().unwrap().to_str().unwrap(), n);
        assert_eq!(fs::read(f.path).unwrap(), data);
    }
}

#[test]
fn changed_file_creates_new_version_and_old_version_stays_restorable() {
    let mut e = setup(64 * KIB);
    let v1 = random_bytes(100_000);
    let p = e.src().join("notes.txt");
    write(&p, &v1);
    e.vault.scan(&e.src()).unwrap();
    e.vault.run_pending().unwrap();
    let id1 = e.version_of("notes.txt");
    std::thread::sleep(std::time::Duration::from_millis(20));
    let v2 = random_bytes(120_000);
    write(&p, &v2);
    let s = e.vault.scan(&e.src()).unwrap();
    assert_eq!(s.new_versions, 1);
    e.vault.run_pending().unwrap();
    let id2 = e.version_of("notes.txt");
    assert_ne!(id1, id2);
    assert_eq!(e.vault.db().version(&id2).unwrap().version_number, 2);
    // rescan with no change: nothing new, nothing re-uploaded
    let s = e.vault.scan(&e.src()).unwrap();
    assert_eq!((s.new_versions, s.unchanged), (0, 1));
    assert_eq!(e.vault.run_pending().unwrap().chunks_uploaded, 0);
    let f1 = e.vault.restore(&id1, &e.out()).unwrap().1.unwrap();
    let f2 = e.vault.restore(&id2, &e.out()).unwrap().1.unwrap();
    assert_eq!(fs::read(&f1.path).unwrap(), v1);
    assert_eq!(fs::read(&f2.path).unwrap(), v2);
    assert!(
        f2.path.to_string_lossy().contains("(restored 1)"),
        "never overwrites an existing file"
    );
}

#[test]
fn deleted_source_never_deletes_backup() {
    let mut e = setup(64 * KIB);
    let data = random_bytes(10_000);
    write(&e.src().join("gone.jpg"), &data);
    e.vault.scan(&e.src()).unwrap();
    e.vault.run_pending().unwrap();
    let v = e.version_of("gone.jpg");
    fs::remove_file(e.src().join("gone.jpg")).unwrap();
    let s = e.vault.scan(&e.src()).unwrap();
    assert_eq!(s.marked_missing, 1);
    e.vault.run_pending().unwrap();
    assert_eq!(
        fs::read(e.vault.restore(&v, &e.out()).unwrap().1.unwrap().path).unwrap(),
        data
    );
}

#[test]
fn source_modified_after_scan_fails_safely() {
    let mut e = setup(64 * KIB);
    let p = e.src().join("live.mp4");
    write(&p, &random_bytes(200_000));
    e.vault.scan(&e.src()).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(20));
    write(&p, &random_bytes(200_000)); // same size, new content+mtime
    let r = e.vault.run_pending().unwrap();
    assert_eq!(r.failed, 1);
    let j = e.vault.db().backup_jobs().unwrap().remove(0);
    assert_eq!(j.error_code.as_deref(), Some("SOURCE_CHANGED"));
    // a rescan picks up the new content as a new version, which backs up fine
    e.vault.scan(&e.src()).unwrap();
    assert_eq!(e.vault.run_pending().unwrap().completed, 1);
}

#[test]
fn pause_and_resume_from_another_connection() {
    let mut e = setup(64 * KIB);
    write(&e.src().join("p.mov"), &random_bytes(64 * 1024 * 8));
    e.vault.scan(&e.src()).unwrap();
    let job = e.vault.db().backup_jobs().unwrap().remove(0).id;
    // A second process (the UI) pauses the job while the engine runs.
    let db_path = e.db_path();
    let f = e.faulty();
    let pauser = std::sync::Arc::new(Pauser {
        db: db_path.clone(),
        job,
        after: 3,
        inner: f.clone(),
    });
    e.vault.attach_provider(e.target, pauser.clone());
    let out = e.vault.run_job(&job).unwrap();
    assert_eq!(out, JobOutcome::Paused);
    let j = e.vault.db().backup_job(&job).unwrap();
    assert_eq!((j.status, j.chunks_done), (JobStatus::Paused, 3));
    assert!(
        e.vault.run_pending().unwrap().completed == 0,
        "paused jobs are not picked up"
    );
    tv_engine::control::resume(&mut tv_queue::Db::open(&db_path).unwrap(), &job).unwrap();
    e.vault.attach_provider(e.target, f.clone());
    assert_eq!(e.vault.run_pending().unwrap().completed, 1);
    assert_eq!(f.chunk_puts(), 8);
}

struct Pauser {
    db: std::path::PathBuf,
    job: tv_core::JobId,
    after: u64,
    inner: std::sync::Arc<tv_storage::testing::FaultyStorage<tv_storage::LocalFsProvider>>,
}
impl tv_storage::StorageProvider for Pauser {
    fn kind(&self) -> &'static str {
        "local"
    }
    fn capabilities(&self) -> tv_storage::StorageCapabilities {
        self.inner.capabilities()
    }
    fn initialize(&self, t: &tv_core::TargetId, v: &tv_core::VaultId) -> tv_core::Result<()> {
        self.inner.initialize(t, v)
    }
    fn health_check(&self) -> tv_core::Result<tv_storage::StorageHealth> {
        self.inner.health_check()
    }
    fn put_object(
        &self,
        k: &tv_storage::ObjectKey,
        d: &[u8],
    ) -> tv_core::Result<tv_storage::RemoteObject> {
        let r = self.inner.put_object(k, d);
        if self.inner.chunk_puts() == self.after {
            let mut db = tv_queue::Db::open(&self.db).unwrap();
            tv_engine::control::pause(&mut db, &self.job).unwrap();
        }
        r
    }
    fn get_object(&self, l: &tv_storage::RemoteLocator) -> tv_core::Result<Vec<u8>> {
        self.inner.get_object(l)
    }
    fn locate(
        &self,
        k: &tv_storage::ObjectKey,
    ) -> tv_core::Result<Option<tv_storage::RemoteLocator>> {
        self.inner.locate(k)
    }
    fn verify(
        &self,
        l: &tv_storage::RemoteLocator,
        h: &tv_core::Hash32,
        s: u64,
    ) -> tv_core::Result<tv_storage::VerificationResult> {
        self.inner.verify(l, h, s)
    }
    fn read_vault_header(&self) -> tv_core::Result<Vec<u8>> {
        self.inner.read_vault_header()
    }
    fn list_manifests(&self) -> tv_core::Result<Vec<tv_storage::RemoteLocator>> {
        self.inner.list_manifests()
    }
    fn delete_object(&self, l: &tv_storage::RemoteLocator) -> tv_core::Result<()> {
        self.inner.delete_object(l)
    }
}

#[test]
fn wrong_password_and_exclusive_lock() {
    let e = setup(64 * KIB);
    let p = e.db_path();
    assert!(
        matches!(
            Vault::unlock(&p, b"nope nope", true),
            Err(Error::InvalidInput(_))
        ),
        "locked while open"
    );
    drop(e.vault);
    assert!(matches!(
        Vault::unlock(&p, b"nope nope", true),
        Err(Error::WrongPassword)
    ));
    assert!(Vault::unlock(&p, PW, true).is_ok());
}

#[test]
fn storage_contains_no_plaintext_names_or_content() {
    let mut e = setup(64 * KIB);
    let marker = b"SECRET-FAMILY-PHOTO-CONTENT-MARKER-0123456789";
    let data: Vec<u8> = marker.iter().cycle().take(300_000).copied().collect();
    write(&e.src().join("Passport_Scan_Private.jpg"), &data);
    e.vault.scan(&e.src()).unwrap();
    e.vault.run_pending().unwrap();
    for f in files_under(&e.store()) {
        let bytes = fs::read(&f).unwrap();
        let name = f.to_string_lossy();
        assert!(
            !name.contains("Passport"),
            "filename leaked into object path"
        );
        assert!(
            !bytes.windows(16).any(|w| w == &marker[..16]),
            "plaintext leaked in {name}"
        );
        assert!(
            !bytes.windows(8).any(|w| w == b"Passport"),
            "filename leaked in {name}"
        );
    }
    // the database audit log never contains filenames either
    let n: i64 = e
        .vault
        .db()
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM audit_logs WHERE details_json LIKE '%Passport%'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(n, 0);
}

#[test]
fn disaster_recovery_without_database() {
    let mut e = setup(64 * KIB);
    let a = random_bytes(500_000);
    let b = random_bytes(0);
    write(&e.src().join("A.MOV"), &a);
    write(&e.src().join("empty.txt"), &b);
    e.vault.scan(&e.src()).unwrap();
    e.vault.run_pending().unwrap();
    let store = e.store();
    let dir = e.dir;
    drop(e.vault);
    fs::remove_file(dir.path().join("tv.db")).unwrap(); // PC died, database lost
    let out = dir.path().join("recovered");
    assert!(matches!(
        tv_engine::recover_from_local_target(&store, b"wrong password!", &out, true),
        Err(Error::WrongPassword)
    ));
    let r = tv_engine::recover_from_local_target(&store, PW, &out, true).unwrap();
    assert_eq!(r.restored.len(), 2);
    assert!(r.failed.is_empty());
    assert_eq!(fs::read(out.join("A.MOV")).unwrap(), a);
    assert_eq!(fs::read(out.join("empty.txt")).unwrap(), b);
}

#[test]
fn tampered_manifest_is_rejected() {
    let mut e = setup(64 * KIB);
    write(&e.src().join("m.jpg"), &random_bytes(100_000));
    e.vault.scan(&e.src()).unwrap();
    e.vault.run_pending().unwrap();
    let m = files_under(&e.store().join("objects/manifests")).remove(0);
    let mut bytes = fs::read(&m).unwrap();
    let mid = bytes.len() / 2;
    bytes[mid] ^= 1;
    fs::write(&m, &bytes).unwrap();
    let v = e.version_of("m.jpg");
    let (_, r) = e.vault.restore(&v, &e.out()).unwrap();
    assert_eq!(r.err().unwrap().code(), ErrorCode::AuthenticationFailed);
}

#[test]
fn second_target_reuses_chunk_encryption_without_nonce_reuse() {
    let mut e = setup(64 * KIB);
    let data = random_bytes(64 * 1024 * 5);
    write(&e.src().join("two.bin"), &data);
    e.vault.scan(&e.src()).unwrap();
    e.vault.run_pending().unwrap();
    // Add an "external HDD" later; existing version gets a job on rescan.
    let hdd = e.dir.path().join("hdd");
    e.vault
        .add_local_target("hdd", &hdd, "external_hdd", 64 * KIB)
        .unwrap();
    e.vault.scan(&e.src()).unwrap();
    assert_eq!(e.vault.run_pending().unwrap().completed, 1);
    // identical objects on both destinations; DB has one nonce per chunk
    let a = chunk_files(&e.store());
    let b = chunk_files(
        hdd.join("objects/chunks")
            .parent()
            .unwrap()
            .parent()
            .unwrap(),
    );
    assert_eq!(a.len(), b.len());
    for (x, y) in a.iter().zip(b.iter()) {
        assert_eq!(fs::read(x).unwrap(), fs::read(y).unwrap());
    }
    let n: i64 = e
        .vault
        .db()
        .conn()
        .query_row("SELECT COUNT(DISTINCT nonce) FROM chunks", [], |r| r.get(0))
        .unwrap();
    assert_eq!(n, 5);
    let v = e.version_of("two.bin");
    assert_eq!(e.vault.db().version_backup_status(&v).unwrap(), (2, 2));
    // Restore still works if the first destination is unplugged.
    fs::rename(e.store(), e.dir.path().join("parked")).unwrap();
    let f = e.vault.restore(&v, &e.out()).unwrap().1.unwrap();
    assert_eq!(fs::read(f.path).unwrap(), data);
}

#[test]
fn nonces_unique_across_many_chunks() {
    let mut e = setup(64 * KIB);
    for i in 0..10 {
        write(
            &e.src().join(format!("f{i}.bin")),
            &random_bytes(64 * 1024 * 10),
        );
    }
    e.vault.scan(&e.src()).unwrap();
    e.vault.run_pending().unwrap();
    let (total, distinct): (i64, i64) = e
        .vault
        .db()
        .conn()
        .query_row(
            "SELECT COUNT(*), COUNT(DISTINCT nonce) FROM chunks",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(total, 100);
    assert_eq!(distinct, 100);
}

#[test]
fn second_device_joins_vault_imports_catalog_and_restores() {
    // Device A (e.g. the PC) backs up to a shared destination.
    let mut a = setup(64 * KIB);
    let data = random_bytes(300_000);
    write(&a.src().join("PC_Document.pdf"), &data);
    a.vault.scan(&a.src()).unwrap();
    a.vault.run_pending().unwrap();
    let store = a.store();

    // Device B (e.g. the iPhone) joins with the password using only the destination.
    let bdir = tempfile::tempdir().unwrap();
    let header = fs::read(store.join("vault.tvk")).unwrap();
    assert!(matches!(
        Vault::join(&bdir.path().join("b.db"), &header, b"wrong password!", true),
        Err(Error::WrongPassword)
    ));
    let _ = fs::remove_file(bdir.path().join("b.db"));
    let _ = fs::remove_file(bdir.path().join("b.lock"));
    let mut b = Vault::join(&bdir.path().join("b.db"), &header, PW, true).unwrap();
    assert_eq!(b.vault_id(), a.vault.vault_id());
    let t = b
        .add_local_target("shared", &store, "local", 64 * KIB)
        .unwrap();
    let rep = b.import_catalog(&t).unwrap();
    assert_eq!((rep.imported, rep.failed), (1, 0));
    assert_eq!(
        b.import_catalog(&t).unwrap().already_known,
        1,
        "import is idempotent"
    );
    let v = b.db().version_list(10, 0, None).unwrap();
    assert_eq!(v[0].name, "PC_Document.pdf");
    assert!(v[0].verified);
    let vid = tv_core::VersionId::parse(&v[0].version_id).unwrap();
    let f = b
        .restore(&vid, &bdir.path().join("out"))
        .unwrap()
        .1
        .unwrap();
    assert_eq!(fs::read(f.path).unwrap(), data);

    // B's own backups go into the same vault and A can import them too.
    let bsrc = bdir.path().join("src");
    write(&bsrc.join("IMG_7777.HEIC"), &random_bytes(100_000));
    b.scan(&bsrc).unwrap();
    assert_eq!(b.run_pending().unwrap().completed, 1);
    let rep = a.vault.import_catalog(&a.target).unwrap();
    assert_eq!(rep.imported, 1);
}

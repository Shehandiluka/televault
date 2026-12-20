//! Large-file tests. Run in release mode, one at a time, e.g.:
//!   cargo test --release -p tv-engine --test large_files -- --ignored --test-threads=1 large_2gb
//!
//! Source files are sparse (a few random 1 MiB islands in a sea of zeros), so
//! they cost no disk space to create; the encrypted chunks and the restored
//! copy DO use real disk space (about 2x the file size).
//! Each test asserts that peak resident memory stays far below the file size,
//! proving the pipeline streams.

mod common;
use common::*;

use std::fs::OpenOptions;
use std::io::{Seek, SeekFrom, Write};
use std::path::Path;
use std::time::Instant;

const MIB: u64 = 1024 * 1024;
const GIB: u64 = 1024 * MIB;

fn make_sparse(path: &Path, size: u64) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut f = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(path)
        .unwrap();
    f.set_len(size).unwrap();
    let island = random_bytes(MIB as usize);
    let n = 16u64;
    for i in 0..n {
        let off = (size / n) * i;
        let len = (size - off).min(MIB);
        f.seek(SeekFrom::Start(off)).unwrap();
        f.write_all(&island[..len as usize]).unwrap();
    }
    // a non-zero tail so truncation would be visible
    if size > 7 {
        f.seek(SeekFrom::Start(size - 7)).unwrap();
        f.write_all(b"THE-END").unwrap();
    }
    f.sync_all().unwrap();
}

/// Peak resident set size of this process in MiB (Linux). None elsewhere.
fn peak_rss_mib() -> Option<u64> {
    let s = std::fs::read_to_string("/proc/self/status").ok()?;
    let line = s.lines().find(|l| l.starts_with("VmHWM:"))?;
    let kb: u64 = line.split_whitespace().nth(1)?.parse().ok()?;
    Some(kb / 1024)
}

fn run_large(size: u64, chunk: u64) {
    let t0 = Instant::now();
    let mut e = setup(chunk);
    let src = e.src().join("LARGE_VIDEO.MOV");
    make_sparse(&src, size);
    let src_sha = sha(&src);
    let t_scan = Instant::now();
    let s = e.vault.scan(&e.src()).unwrap();
    assert_eq!(s.new_versions, 1);
    let scan_s = t_scan.elapsed().as_secs_f64();
    let t_up = Instant::now();
    let r = e.vault.run_pending().unwrap();
    assert_eq!(r.completed, 1, "{r:?}");
    let up_s = t_up.elapsed().as_secs_f64();
    let v = e.version_of("LARGE_VIDEO.MOV");
    let row = e.vault.db().version(&v).unwrap();
    assert_eq!(row.chunk_count, size.div_ceil(chunk));
    assert_eq!(chunk_files(&e.store()).len() as u64, row.chunk_count);
    let t_re = Instant::now();
    let f = e.vault.restore(&v, &e.out()).unwrap().1.unwrap();
    let re_s = t_re.elapsed().as_secs_f64();
    assert_eq!(f.size, size);
    assert_eq!(sha(&f.path), src_sha);
    let rss = peak_rss_mib();
    eprintln!(
        "LARGE size={} MiB chunk={} MiB chunks={} scan+hash={scan_s:.1}s backup+verify={up_s:.1}s restore+verify={re_s:.1}s total={:.1}s peak_rss={:?} MiB",
        size / MIB, chunk / MIB, row.chunk_count, t0.elapsed().as_secs_f64(), rss
    );
    if let Some(rss) = rss {
        // Bounded by a few chunk buffers, not by file size.
        assert!(
            rss < 64 + chunk / MIB * 8,
            "peak RSS {rss} MiB too high for streaming"
        );
    }
}

#[test]
#[ignore]
fn large_100mb() {
    run_large(100 * MIB, 8 * MIB);
}

#[test]
#[ignore]
fn large_2gb() {
    run_large(2 * GIB + 12345, 8 * MIB);
}

#[test]
#[ignore]
fn large_10gb() {
    run_large(10 * GIB, 8 * MIB);
}

#[test]
#[ignore]
fn large_50gb() {
    // Needs ~100 GB free disk (chunks + restored copy).
    run_large(50 * GIB, 64 * MIB);
}

#[test]
#[ignore]
fn many_chunks_small_chunk_size() {
    // 5,000 chunk records for one file
    run_large(5000 * 64 * 1024 - 3, 64 * 1024);
}

//! Crash-simulation checkpoints.
//!
//! With the `fault-injection` feature, setting `TV_FAULT_ABORT=<name>:<n>`
//! makes the process call `std::process::abort()` the n-th time checkpoint
//! `<name>` is reached — no destructors, no flushes, exactly like a crash or
//! power cut from the application's point of view. Without the feature this
//! compiles to nothing.

#[cfg(feature = "fault-injection")]
pub fn checkpoint(name: &str) {
    use std::collections::HashMap;
    use std::sync::Mutex;
    static COUNTS: Mutex<Option<HashMap<String, u64>>> = Mutex::new(None);
    let Ok(spec) = std::env::var("TV_FAULT_ABORT") else {
        return;
    };
    let Some((want, n)) = spec.split_once(':') else {
        return;
    };
    if want != name {
        return;
    }
    let n: u64 = n.parse().unwrap_or(u64::MAX);
    let mut g = COUNTS.lock().unwrap();
    let c = g
        .get_or_insert_with(HashMap::new)
        .entry(name.to_string())
        .or_insert(0);
    *c += 1;
    if *c >= n {
        eprintln!("[fault-injection] aborting at checkpoint {name} #{c}");
        std::process::abort();
    }
}

#[cfg(not(feature = "fault-injection"))]
#[inline(always)]
pub fn checkpoint(_name: &str) {}

//! Dev-only analysis evaluations (opt-in, `#[ignore]`d tests): BPM and key
//! detection against reference sets, the release gate's long-track timing,
//! memory measurements. Not part of the app.
//!
//! This module holds what they share: running tracks on worker threads,
//! number settings from the environment and where a run's per-track CSV
//! goes by default.

mod bpm_reference;
mod key_reference;

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

/// `work` on each of `items` (with its index), `jobs` at a time; the
/// results it gives, in the order they finished.
pub(crate) fn on_workers<T: Sync, R: Send>(
    items: &[T],
    jobs: usize,
    work: impl Fn(usize, &T) -> Option<R> + Sync,
) -> Vec<R> {
    let next = AtomicUsize::new(0);
    let results = Mutex::new(Vec::with_capacity(items.len()));
    std::thread::scope(|scope| {
        for _ in 0..jobs.max(1) {
            scope.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(item) = items.get(i) else {
                        break;
                    };
                    if let Some(result) = work(i, item) {
                        results.lock().unwrap().push(result);
                    }
                }
            });
        }
    });
    results.into_inner().unwrap()
}

/// The environment variable `name` as a whole number; none when unset or
/// not one.
pub(crate) fn env_usize(name: &str) -> Option<usize> {
    std::env::var(name).ok()?.trim().parse().ok()
}

/// `test-results/<folder>/<local time>_<set>.csv` in the repository, `set`
/// kept to letters, digits and `-`.
pub(crate) fn default_csv_path(folder: &str, set: &str) -> PathBuf {
    let set: String = set
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let set = set.trim_matches('_');
    let time = chrono::Local::now().format("%Y-%m-%d_%H%M%S");
    let backend = Path::new(env!("CARGO_MANIFEST_DIR"));
    backend
        .parent()
        .unwrap_or(backend)
        .join("test-results")
        .join(folder)
        .join(format!("{time}_{set}.csv"))
}

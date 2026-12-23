// Phase 2: per-scan context shared by every scanner.
//
// Carries the four cross-cutting concerns that used to be scattered or
// absent:
//   1. Cancellation — scanners check `is_cancelled()` in long loops.
//   2. Shared size cache — a path's recursive size is measured at most
//      once per scan, regardless of how many scanners want it.
//   3. Coverage counters — honest accounting of what we inspected vs.
//      skipped (satisfies the spec's "do not interpret errors as empty"
//      rule).
//   4. Progress emission — forwarded to a Tauri event by the command
//      layer; scanners don't know about Tauri.

use crate::models::{CoverageReport, ScanMode, ScanProgress};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;
use tokio::sync::mpsc::UnboundedSender;

/// Counters that every scanner bumps as it works. Atomics so par_iter
/// across scanners is lock-free.
#[derive(Default)]
pub struct ScanCoverage {
    pub paths_discovered: AtomicUsize,
    pub paths_inspected: AtomicUsize,
    pub paths_skipped_permission: AtomicUsize,
    pub paths_skipped_other: AtomicUsize,
    pub bytes_accounted: AtomicU64,
}

#[derive(Clone)]
pub struct ScanContext {
    pub session_id: String,
    pub mode: ScanMode,
    /// Optional root for CustomFolder / ExternalDrive modes.
    pub custom_root: Option<PathBuf>,
    /// Phase 9: minimum size for `LargeFilesScanner`.
    pub large_file_threshold: u64,
    /// v4: the user's protection rules, applied while listing.
    pub rules: Arc<crate::safety::rules::ProtectionRules>,
    pub cancel: Arc<AtomicBool>,
    pub coverage: Arc<ScanCoverage>,
    size_cache: Arc<Mutex<HashMap<PathBuf, u64>>>,
    progress_tx: Option<UnboundedSender<ScanProgress>>,
    started: Instant,
}

impl ScanContext {
    pub fn new(
        session_id: String,
        mode: ScanMode,
        custom_root: Option<PathBuf>,
        cancel: Arc<AtomicBool>,
        progress_tx: Option<UnboundedSender<ScanProgress>>,
    ) -> Self {
        Self {
            session_id,
            mode,
            custom_root,
            large_file_threshold: crate::scanners::large_files::DEFAULT_THRESHOLD,
            rules: Default::default(),
            cancel,
            coverage: Arc::new(ScanCoverage::default()),
            size_cache: Arc::new(Mutex::new(HashMap::new())),
            progress_tx,
            started: Instant::now(),
        }
    }

    /// Lightweight ctx for tests and for scanners that don't need progress.
    pub fn for_tests() -> Self {
        Self::new(
            "test".into(),
            ScanMode::Deep,
            None,
            Arc::new(AtomicBool::new(false)),
            None,
        )
    }

    /// Builder: override the large-file threshold (bytes).
    pub fn with_large_file_threshold(mut self, bytes: u64) -> Self {
        self.large_file_threshold = bytes;
        self
    }

    pub fn with_rules(mut self, rules: crate::safety::rules::ProtectionRules) -> Self {
        self.rules = Arc::new(rules);
        self
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }

    pub fn elapsed_ms(&self) -> u64 {
        self.started.elapsed().as_millis() as u64
    }

    /// Cached recursive size measurement. Two scanners asking for the same
    /// path pay the walk cost once per scan. Also bumps coverage counters.
    pub fn measured_size(&self, path: &Path) -> std::io::Result<u64> {
        let key = path.to_path_buf();

        if let Ok(cache) = self.size_cache.lock() {
            if let Some(v) = cache.get(&key) {
                return Ok(*v);
            }
        }
        match crate::safety::deletion::measure_size(path) {
            Ok(size) => {
                if let Ok(mut cache) = self.size_cache.lock() {
                    cache.insert(key, size);
                }
                self.coverage.paths_inspected.fetch_add(1, Ordering::Relaxed);
                self.coverage.bytes_accounted.fetch_add(size, Ordering::Relaxed);
                Ok(size)
            }
            Err(e) => {
                if is_permission_error(&e) {
                    self.coverage.paths_skipped_permission.fetch_add(1, Ordering::Relaxed);
                } else {
                    self.coverage.paths_skipped_other.fetch_add(1, Ordering::Relaxed);
                }
                Err(e)
            }
        }
    }

    pub fn note_discovered(&self, n: usize) {
        self.coverage.paths_discovered.fetch_add(n, Ordering::Relaxed);
    }

    pub fn note_permission_denied(&self) {
        self.coverage.paths_skipped_permission.fetch_add(1, Ordering::Relaxed);
    }

    pub fn note_skipped_other(&self) {
        self.coverage.paths_skipped_other.fetch_add(1, Ordering::Relaxed);
    }

    pub fn emit_progress(&self, scanner: &str, items_so_far: usize, finished: bool) {
        if let Some(tx) = &self.progress_tx {
            let _ = tx.send(ScanProgress {
                session_id: self.session_id.clone(),
                current_scanner: scanner.to_string(),
                items_found_so_far: items_so_far,
                elapsed_ms: self.elapsed_ms(),
                finished,
            });
        }
    }

    pub fn coverage_snapshot(&self, scanners_run: Vec<String>, cancelled: bool) -> CoverageReport {
        CoverageReport {
            paths_discovered: self.coverage.paths_discovered.load(Ordering::Relaxed),
            paths_inspected: self.coverage.paths_inspected.load(Ordering::Relaxed),
            paths_skipped_permission: self.coverage.paths_skipped_permission.load(Ordering::Relaxed),
            paths_skipped_other: self.coverage.paths_skipped_other.load(Ordering::Relaxed),
            bytes_accounted: self.coverage.bytes_accounted.load(Ordering::Relaxed),
            elapsed_ms: self.elapsed_ms(),
            scanners_run,
            scanners_cancelled: cancelled,
        }
    }
}

fn is_permission_error(e: &std::io::Error) -> bool {
    matches!(e.kind(), std::io::ErrorKind::PermissionDenied)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::io::Write;

    #[test]
    fn measured_size_caches() {
        let ctx = ScanContext::for_tests();
        let dir = std::env::temp_dir().join(format!("mc-ctx-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let f = dir.join("a.bin");
        let mut fh = fs::File::create(&f).unwrap();
        fh.write_all(&[0u8; 1024]).unwrap();

        let a = ctx.measured_size(&dir).unwrap();
        let before = ctx.coverage.paths_inspected.load(Ordering::Relaxed);
        let b = ctx.measured_size(&dir).unwrap();
        let after = ctx.coverage.paths_inspected.load(Ordering::Relaxed);
        assert_eq!(a, b);
        assert_eq!(before, after, "second call should hit cache, not bump inspected");

        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn cancellation_flag_propagates() {
        let ctx = ScanContext::for_tests();
        assert!(!ctx.is_cancelled());
        ctx.cancel.store(true, Ordering::Relaxed);
        assert!(ctx.is_cancelled());
    }

    #[test]
    fn coverage_snapshot_records_counts() {
        let ctx = ScanContext::for_tests();
        ctx.note_discovered(3);
        ctx.note_permission_denied();
        let snap = ctx.coverage_snapshot(vec!["alpha".into(), "beta".into()], false);
        assert_eq!(snap.paths_discovered, 3);
        assert_eq!(snap.paths_skipped_permission, 1);
        assert_eq!(snap.scanners_run.len(), 2);
        assert!(!snap.scanners_cancelled);
    }
}

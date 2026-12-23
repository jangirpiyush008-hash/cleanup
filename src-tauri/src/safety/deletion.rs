// Moves selected items to Trash / Recycle Bin. Never permanent-delete.
// Re-validates every item at delete time against ProtectedPaths.
//
// Phase 10 hardening (all additive — no earlier check was removed):
//   0. Risk gate: an item labelled `Protected` is refused here, regardless
//      of what the frontend sent. Previously only the UI hid the button.
//   4. Fingerprint re-verification (mount boundary, identity, size, mtime,
//      content hash) — see `safety::fingerprint`. Items without a scan-time
//      fingerprint are refused when `require_fingerprint` is set (default).
// `preflight` runs every check without touching the filesystem, so tests
// can prove the gates without moving anything to the real Trash.

use crate::models::{DeletionOutcome, DeletionResult, RiskLevel, ScanItem};
use crate::safety::fingerprint;
use crate::safety::protected_paths::{PathScope, ProtectedPaths, Verdict};
use std::path::{Path, PathBuf};

pub struct DeletionEngine;

pub struct Options {
    pub ignore_size_mismatch: bool,
    /// Phase 10: refuse items that carry no scan-time fingerprint.
    pub require_fingerprint: bool,
    /// v4: which path policy applies. `Standard` unless the request came
    /// from the uninstaller or the duplicate review.
    pub scope: PathScope,
}
impl Default for Options {
    fn default() -> Self { Self { ignore_size_mismatch: false, require_fingerprint: true, scope: PathScope::Standard } }
}

impl DeletionEngine {
    /// Move a batch to Trash. Per-item failures never abort the batch.
    pub fn move_batch_to_trash(items: Vec<ScanItem>, opts: Options) -> Vec<DeletionResult> {
        items.into_iter().map(|i| Self::move_one(i, &opts)).collect()
    }

    /// Every safety check, in order. Returns the canonical path to trash,
    /// or the reason the item must be skipped. Never modifies anything.
    pub fn preflight(item: &ScanItem, opts: &Options) -> Result<PathBuf, String> {
        // 0. Risk gate — Protected items are never deletable from this app.
        if item.risk == RiskLevel::Protected {
            return Err("Protected item — Mac Cleaner never deletes it. Use Finder / Explorer if you really want it gone.".into());
        }

        // 1. Re-check ProtectedPaths at delete time — the scan-time risk
        //    label is advisory only. Belt-and-braces.
        if let Verdict::Blocked(reason) = ProtectedPaths::check_scope(opts.scope, &item.path) {
            return Err(reason);
        }

        let path = Path::new(&item.path);

        // 2. Must exist (lstat: a dangling symlink still "exists" here and
        //    is then refused by the canonicalize step).
        let lstat = std::fs::symlink_metadata(path).map_err(|_| "Path no longer exists.".to_string())?;

        // 2b. v4: the item itself must not be a symlink. Resolving it would
        //     move whatever it points at, not what the user reviewed.
        if lstat.file_type().is_symlink() {
            return Err("Symlink target rejected: this is a link to somewhere else; links are left alone.".into());
        }

        // 2c. v4: only this user's own files. MacBot never asks for an
        //     administrator password.
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if lstat.uid() != unsafe { libc::geteuid() } {
                return Err("Owned by the system or another user. MacBot never asks for an administrator password.".into());
            }
        }

        // 3. Symlink escape check — resolve to canonical and re-validate.
        let canonical = std::fs::canonicalize(path)
            .map_err(|e| format!("Could not resolve path: {}", e))?;
        if let Verdict::Blocked(reason) = ProtectedPaths::check_scope(opts.scope, &canonical) {
            return Err(format!("Symlink target rejected: {}", reason));
        }

        // 4. Phase 10: scan-time fingerprint must still match.
        match &item.fingerprint {
            Some(fp) => fingerprint::verify(fp, path)?,
            None if opts.require_fingerprint => {
                return Err("No scan-time fingerprint for this item; re-scan before cleaning.".into());
            }
            None => {}
        }

        // 5. Size sanity — if the item changed drastically between scan
        //    and delete, treat as suspicious and skip. (Still useful for
        //    directories, whose contents the fingerprint doesn't hash.)
        if !opts.ignore_size_mismatch && item.size > 0 {
            if let Ok(current) = measure_size(&canonical) {
                let ratio = current as f64 / item.size as f64;
                if !(0.05..=10.0).contains(&ratio) {
                    return Err("Size changed significantly since scan; skipped for safety.".into());
                }
            }
        }

        Ok(canonical)
    }

    pub fn move_one(item: ScanItem, opts: &Options) -> DeletionResult {
        let canonical = match Self::preflight(&item, opts) {
            Ok(p) => p,
            Err(reason) => {
                return DeletionResult {
                    item,
                    outcome: DeletionOutcome::Skipped { reason },
                    bytes_reclaimed: 0,
                };
            }
        };

        // 6. Move to Trash (NSFileManager on macOS, Recycle Bin on Windows).
        //    Never rm; never permanent delete.
        match crate::platform::trash::move_to_trash(&canonical) {
            Ok(_) => DeletionResult {
                bytes_reclaimed: item.size,
                item,
                outcome: DeletionOutcome::MovedToTrash,
            },
            Err(e) => DeletionResult {
                item,
                outcome: DeletionOutcome::Failed { reason: format!("{}", e) },
                bytes_reclaimed: 0,
            },
        }
    }
}

/// Recursive size measurement (logical bytes, hard links counted once,
/// symlinks never followed, one filesystem). Skips files it can't read.
pub fn measure_size(path: &Path) -> std::io::Result<u64> {
    crate::safety::measure::measure_tree(path).map(|m| m.logical)
}

// ─── Tests ────────────────────────────────────────────────────────
#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{Category, RiskLevel, ScanItem};
    use std::fs;
    use std::io::Write;
    use std::path::PathBuf;

    fn tmp_dir() -> PathBuf {
        let p = std::env::temp_dir().join(format!("mc-tests-{}", uuid_ish()));
        fs::create_dir_all(&p).unwrap();
        p
    }
    fn uuid_ish() -> String {
        format!("{:x}", std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos())
    }
    fn item(path: PathBuf, size: u64) -> ScanItem {
        ScanItem::new(
            path.to_string_lossy().into_owned(),
            size,
            "test",
            Category::Other,
            RiskLevel::SafeToClean,
            "test",
            "test",
            None,
        )
    }

    #[test]
    fn protected_input_is_skipped() {
        let bad = ScanItem::new(
            "/System".into(),
            10_000,
            "system",
            Category::Other,
            RiskLevel::SafeToClean,   // mislabelled on purpose
            "", "", None,
        );
        let r = DeletionEngine::move_one(bad, &Options::default());
        assert!(matches!(r.outcome, DeletionOutcome::Skipped { .. }));
    }

    #[test]
    fn missing_path_is_skipped_not_failed() {
        let ghost = std::env::temp_dir().join("mc-does-not-exist");
        let it = item(ghost, 100);
        let r = DeletionEngine::move_one(it, &Options::default());
        assert!(matches!(r.outcome, DeletionOutcome::Skipped { .. }));
    }

    #[test]
    fn size_mismatch_skipped() {
        let dir = tmp_dir();
        let path = dir.join("cache.bin");
        let mut f = fs::File::create(&path).unwrap();
        f.write_all(&[0u8; 128]).unwrap();
        // Claim scan-time size was 1MB when it's actually 128 bytes.
        // (Fingerprinted, so the item reaches the size check — Phase 10.)
        let mut it = item(path.clone(), 1_000_000);
        it.fingerprint = crate::safety::fingerprint::capture(&path);
        let r = DeletionEngine::move_one(it, &Options::default());
        match r.outcome {
            DeletionOutcome::Skipped { reason } => assert!(reason.contains("Size changed"), "{}", reason),
            other => panic!("expected size-mismatch skip, got {:?}", other),
        }
        // Cleanup
        fs::remove_dir_all(dir).ok();
    }

    #[cfg(unix)]
    #[test]
    fn symlink_escape_refused() {
        let dir = tmp_dir();
        let link = dir.join("trap");
        std::os::unix::fs::symlink("/System", &link).unwrap();
        let it = item(link, 0);
        let r = DeletionEngine::move_one(it, &Options { ignore_size_mismatch: true, ..Default::default() });
        assert!(matches!(r.outcome, DeletionOutcome::Skipped { .. }));
        fs::remove_dir_all(dir).ok();
    }

    // ─── Phase 10 ─────────────────────────────────────────────────

    fn fingerprinted(path: PathBuf, size: u64) -> ScanItem {
        let mut it = item(path.clone(), size);
        it.fingerprint = crate::safety::fingerprint::capture(&path);
        it
    }

    #[test]
    fn protected_risk_refused_even_for_deletable_path() {
        let dir = tmp_dir();
        let p = dir.join("huge.dmg");
        fs::write(&p, [0u8; 64]).unwrap();
        let mut it = fingerprinted(p, 64);
        it.risk = RiskLevel::Protected; // e.g. a large file in ~/Downloads
        let err = DeletionEngine::preflight(&it, &Options::default()).unwrap_err();
        assert!(err.contains("Protected"), "{}", err);
        let r = DeletionEngine::move_one(it, &Options::default());
        assert!(matches!(r.outcome, DeletionOutcome::Skipped { .. }));
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn missing_fingerprint_refused_by_default() {
        let dir = tmp_dir();
        let p = dir.join("cache.bin");
        fs::write(&p, [1u8; 32]).unwrap();
        let it = item(p, 32); // no fingerprint
        let err = DeletionEngine::preflight(&it, &Options::default()).unwrap_err();
        assert!(err.contains("fingerprint"), "{}", err);
        let lenient = Options { require_fingerprint: false, ..Default::default() };
        assert!(DeletionEngine::preflight(&it, &lenient).is_ok());
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn untouched_fingerprinted_item_passes_preflight() {
        let dir = tmp_dir();
        let p = dir.join("cache.bin");
        fs::write(&p, [2u8; 4096]).unwrap();
        let it = fingerprinted(p.clone(), 4096);
        let canon = DeletionEngine::preflight(&it, &Options::default()).unwrap();
        assert_eq!(canon, fs::canonicalize(&p).unwrap());
        fs::remove_dir_all(dir).ok();
    }

    // v4: a link to an otherwise deletable file used to pass and would have
    // trashed the target.
    #[cfg(unix)]
    #[test]
    fn symlink_to_a_deletable_file_is_refused() {
        let dir = tmp_dir();
        let target = dir.join("real.bin");
        fs::write(&target, [1u8; 64]).unwrap();
        let link = dir.join("link.bin");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        let err = DeletionEngine::preflight(&fingerprinted(link, 64), &Options::default()).unwrap_err();
        assert!(err.contains("link"), "{}", err);
        assert!(target.exists());
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn traversal_out_of_an_allowed_folder_is_refused() {
        let it = item(PathBuf::from("/tmp/x/../../etc/hosts"), 0);
        assert!(DeletionEngine::preflight(&it, &Options::default()).is_err());
    }

    #[test]
    fn modified_after_scan_is_skipped_not_trashed() {
        let dir = tmp_dir();
        let p = dir.join("cache.bin");
        fs::write(&p, [3u8; 4096]).unwrap();
        let it = fingerprinted(p.clone(), 4096);
        fs::write(&p, [4u8; 4096]).unwrap(); // same size, new content
        let r = DeletionEngine::move_one(it, &Options::default());
        match r.outcome {
            DeletionOutcome::Skipped { reason } => assert!(reason.contains("since the scan"), "{}", reason),
            other => panic!("expected Skipped, got {:?}", other),
        }
        assert!(p.exists(), "file must still be in place");
        fs::remove_dir_all(dir).ok();
    }
}

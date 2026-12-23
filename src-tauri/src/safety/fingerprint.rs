// Phase 10: scan-time fingerprints, re-verified at delete time.
//
// Closes the TOCTOU gap between "the user reviewed this item" and "we move
// it to Trash" (audit finding #3). At scan time each item gets a snapshot
// of its identity and content; immediately before `trash::delete` the
// snapshot is re-taken and compared. Any drift → the item is skipped with
// a reason, never deleted.
//
// What is compared:
//   - dev (st_dev)     → mount boundary: the path must still live on the
//                        same filesystem it was scanned on (e.g. a volume
//                        was swapped, or a mount was placed over the path).
//   - ino (st_ino)     → identity: same object, not a replacement.
//   - is_dir           → a file did not become a folder or vice versa.
//   - size (files)     → exact.
//   - mtime (files)    → exact.
//   - sha256 (files ≤ 1 MiB) → content unchanged even if size/mtime were
//                        forged back.
//
// Deliberately NOT compared for directories: mtime. A directory's mtime
// changes whenever a direct child is added/removed — i.e. constantly for
// any live cache — so checking it would make every cache uncleanable. For
// directories we rely on dev + ino (same folder, same filesystem) plus the
// deletion engine's existing drastic-size-change guard.
//
// Windows: std cannot read volume serial / file index on stable, so dev +
// ino are None there and only the size / mtime / hash checks apply.

use crate::models::ScanFingerprint;
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::Path;

/// Files at or below this size get a content hash.
pub const HASH_MAX_BYTES: u64 = 1024 * 1024;

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{:02x}", b)).collect()
}

/// Stable item id: hex SHA-256 of the path string.
pub fn path_id(path: &str) -> String {
    hex(&Sha256::digest(path.as_bytes()))
}

fn sha256_file(path: &Path) -> Option<String> {
    let mut f = std::fs::File::open(path).ok()?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Some(hex(&h.finalize()))
}

#[cfg(unix)]
fn dev_ino(md: &std::fs::Metadata) -> (Option<u64>, Option<u64>) {
    use std::os::unix::fs::MetadataExt;
    (Some(md.dev()), Some(md.ino()))
}

#[cfg(not(unix))]
fn dev_ino(_md: &std::fs::Metadata) -> (Option<u64>, Option<u64>) {
    (None, None)
}

fn mtime(md: &std::fs::Metadata) -> (Option<i64>, Option<u32>) {
    match md.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()) {
        Some(d) => (Some(d.as_secs() as i64), Some(d.subsec_nanos())),
        None => (None, None),
    }
}

/// Snapshot `path` (not following a final symlink). None if it can't be
/// stat'ed — such an item can't be cleaned later.
pub fn capture(path: &Path) -> Option<ScanFingerprint> {
    let md = std::fs::symlink_metadata(path).ok()?;
    let (dev, ino) = dev_ino(&md);
    let (mtime_secs, mtime_nanos) = mtime(&md);
    let is_dir = md.is_dir();
    let size_bytes = if md.is_file() { md.len() } else { 0 };
    let sha256 = if md.is_file() && md.len() <= HASH_MAX_BYTES { sha256_file(path) } else { None };
    Some(ScanFingerprint { is_dir, size_bytes, dev, ino, mtime_secs, mtime_nanos, sha256, tree: None })
}

/// (device, inode) of the item itself, not following a final symlink.
pub fn capture_identity(path: &Path) -> Option<(Option<u64>, Option<u64>)> {
    std::fs::symlink_metadata(path).ok().map(|md| dev_ino(&md))
}

/// v4: like `capture`, plus a contents stamp for folders nothing should be
/// writing to. `verify` then refuses the folder if anything inside changed.
pub fn capture_strict(path: &Path) -> Option<ScanFingerprint> {
    let mut fp = capture(path)?;
    if fp.is_dir {
        fp.tree = tree_stamp(path);
    }
    Some(fp)
}

fn tree_stamp(path: &Path) -> Option<crate::models::TreeStamp> {
    let m = crate::safety::measure::measure_tree(path).ok()?;
    Some(crate::models::TreeStamp { files: m.files, logical: m.logical, newest: m.newest })
}

/// Re-take the snapshot and compare. `Err(reason)` on any drift.
pub fn verify(scan: &ScanFingerprint, path: &Path) -> Result<(), String> {
    let now = capture(path).ok_or_else(|| "Could not re-read the item to verify it.".to_string())?;

    if let (Some(a), Some(b)) = (scan.dev, now.dev) {
        if a != b {
            return Err("Item is now on a different filesystem than when scanned (mount boundary); skipped for safety.".into());
        }
    }
    if let (Some(a), Some(b)) = (scan.ino, now.ino) {
        if a != b {
            return Err("Item was replaced since the scan; re-scan and review again.".into());
        }
    }
    if scan.is_dir != now.is_dir {
        return Err("Item changed type (file ↔ folder) since the scan; skipped.".into());
    }
    if !scan.is_dir {
        if scan.size_bytes != now.size_bytes {
            return Err("File size changed since the scan; skipped.".into());
        }
        if (scan.mtime_secs, scan.mtime_nanos) != (now.mtime_secs, now.mtime_nanos) {
            return Err("File was modified since the scan; skipped.".into());
        }
        if scan.sha256.is_some() && scan.sha256 != now.sha256 {
            return Err("File contents changed since the scan; skipped.".into());
        }
    }
    if let Some(t) = &scan.tree {
        if tree_stamp(path).as_ref() != Some(t) {
            return Err("Something inside this folder changed since the scan; skipped.".into());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::io::Write;
    use std::path::PathBuf;

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("mc-fp-{}-{}", tag, uuid::Uuid::new_v4()));
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn write(p: &Path, bytes: &[u8]) {
        fs::File::create(p).unwrap().write_all(bytes).unwrap();
    }

    fn set_mtime(p: &Path, t: std::time::SystemTime) {
        fs::OpenOptions::new().write(true).open(p).unwrap().set_modified(t).unwrap();
    }

    #[test]
    fn path_id_is_sha256_hex() {
        let a = path_id("/Users/x/Library/Caches/foo");
        assert_eq!(a.len(), 64);
        assert!(a.chars().all(|c| c.is_ascii_hexdigit()));
        assert_eq!(a, path_id("/Users/x/Library/Caches/foo"));
        assert_ne!(a, path_id("/Users/x/Library/Caches/fop"));
        // Known vector: SHA-256("abc").
        assert_eq!(path_id("abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }

    #[test]
    fn capture_hashes_small_files_only() {
        let d = tmp("cap");
        write(&d.join("small.bin"), &[1u8; 100]);
        fs::File::create(d.join("big.bin")).unwrap().set_len(HASH_MAX_BYTES + 1).unwrap();
        let s = capture(&d.join("small.bin")).unwrap();
        assert!(!s.is_dir && s.size_bytes == 100 && s.sha256.is_some());
        let b = capture(&d.join("big.bin")).unwrap();
        assert!(b.sha256.is_none() && b.size_bytes == HASH_MAX_BYTES + 1);
        let dir = capture(&d).unwrap();
        assert!(dir.is_dir && dir.sha256.is_none());
        assert!(capture(&d.join("missing")).is_none());
        fs::remove_dir_all(d).ok();
    }

    #[test]
    fn unchanged_item_verifies() {
        let d = tmp("ok");
        let f = d.join("cache.db");
        write(&f, b"cached bytes");
        let fp = capture(&f).unwrap();
        assert!(verify(&fp, &f).is_ok());
        assert!(verify(&capture(&d).unwrap(), &d).is_ok());
        fs::remove_dir_all(d).ok();
    }

    #[test]
    fn same_size_same_mtime_different_content_caught_by_hash() {
        let d = tmp("hash");
        let f = d.join("a.bin");
        write(&f, b"AAAA");
        let fp = capture(&f).unwrap();
        let t = fs::metadata(&f).unwrap().modified().unwrap();
        write(&f, b"BBBB");
        set_mtime(&f, t); // forge mtime back
        let err = verify(&fp, &f).unwrap_err();
        assert!(err.contains("contents changed"), "{}", err);
        fs::remove_dir_all(d).ok();
    }

    #[test]
    fn mtime_change_rejected() {
        let d = tmp("mtime");
        let f = d.join("a.bin");
        write(&f, b"same");
        let fp = capture(&f).unwrap();
        set_mtime(&f, std::time::SystemTime::now() + std::time::Duration::from_secs(60));
        let err = verify(&fp, &f).unwrap_err();
        assert!(err.contains("modified"), "{}", err);
        fs::remove_dir_all(d).ok();
    }

    #[test]
    fn size_change_rejected() {
        let d = tmp("size");
        let f = d.join("a.bin");
        write(&f, b"1234");
        let fp = capture(&f).unwrap();
        write(&f, b"12345");
        assert!(verify(&fp, &f).unwrap_err().contains("size changed"));
        fs::remove_dir_all(d).ok();
    }

    #[cfg(unix)]
    #[test]
    fn replaced_file_rejected_even_if_identical() {
        let d = tmp("replace");
        let f = d.join("a.bin");
        write(&f, b"same content");
        let fp = capture(&f).unwrap();
        let t = fs::metadata(&f).unwrap().modified().unwrap();
        // Keep the old inode alive so the new file can't reuse its number.
        fs::rename(&f, d.join("old.bin")).unwrap();
        write(&f, b"same content");
        set_mtime(&f, t);
        let err = verify(&fp, &f).unwrap_err();
        assert!(err.contains("replaced"), "{}", err);
        fs::remove_dir_all(d).ok();
    }

    #[cfg(unix)]
    #[test]
    fn different_filesystem_rejected() {
        let d = tmp("mount");
        let f = d.join("a.bin");
        write(&f, b"x");
        let mut fp = capture(&f).unwrap();
        fp.dev = fp.dev.map(|v| v ^ 0xdead_beef); // simulate a different volume
        let err = verify(&fp, &f).unwrap_err();
        assert!(err.contains("different filesystem"), "{}", err);
        fs::remove_dir_all(d).ok();
    }

    #[test]
    fn strict_folder_rejects_any_change_inside() {
        let d = tmp("strict");
        let c = d.join("target");
        fs::create_dir_all(c.join("deep")).unwrap();
        write(&c.join("deep/a"), b"one");
        let fp = capture_strict(&c).unwrap();
        assert!(fp.tree.is_some());
        assert!(verify(&fp, &c).is_ok());
        write(&c.join("deep/b"), b"x");
        assert!(verify(&fp, &c).unwrap_err().contains("inside this folder changed"));
        fs::remove_dir_all(d).ok();
    }

    #[test]
    fn live_directory_still_verifies_but_type_swap_does_not() {
        let d = tmp("dir");
        let c = d.join("Cache");
        fs::create_dir_all(&c).unwrap();
        let fp = capture(&c).unwrap();
        write(&c.join("new-entry"), b"x"); // dir mtime changes — allowed
        assert!(verify(&fp, &c).is_ok());
        fs::remove_dir_all(&c).unwrap();
        write(&c, b"now a file");
        assert!(verify(&fp, &c).is_err());
        fs::remove_dir_all(d).ok();
    }
}

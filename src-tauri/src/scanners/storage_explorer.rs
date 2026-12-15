// Phase 9: Storage explorer.
//
// Builds a size tree under a root for a treemap / sunburst UI. Every node
// carries apparent bytes (`st_size`) AND allocated bytes (`st_blocks*512` —
// what the disk really spends; lower for sparse, compressed, or cloud-
// evicted files). Totals always cover the full subtree even when the
// returned `children` were trimmed by `max_depth` / `top_children`, so the
// treemap's rectangles are honest.
//
// Hard rules enforced:
//   - READ-ONLY, STAT-ONLY. `read_dir` + `lstat`; no file is opened.
//   - SYMLINKS NEVER FOLLOWED (shown as `Other`, 0 bytes).
//   - NEVER CROSSES A MOUNT BOUNDARY (Unix `st_dev`). Other filesystems are
//     `MountPoint` leaves with 0 bytes — never counted toward this volume.
//   - HARD LINKS COUNTED ONCE (`(st_dev, st_ino)` when `nlink > 1`).
//   - HONEST. A directory that refuses `read_dir` is `permission_denied`;
//     it and every ancestor are `incomplete` (sizes are a lower bound).
//   - Packages (.app, Photos / iMovie / Final Cut libraries, …) are measured
//     whole and shown as a single `Package` leaf.
//   - Cancellation checked per entry; a cancelled tree is marked incomplete.
//
// Also hosts `validate_scan_root`, the single gate for user-supplied roots
// (CustomFolder / ExternalDrive scan modes and this explorer).

use crate::models::{
    ScanMode, StorageExplorerReport, StorageNode, StorageNodeKind, StorageTotals,
};
use crate::platform;
use crate::scanners::photo_library::{file_stat, library_kind};
use crate::scanners::ScanContext;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;

pub const DEFAULT_MAX_DEPTH: u32 = 3;
pub const DEFAULT_TOP_CHILDREN: u32 = 12;
const MAX_DEPTH_LIMIT: u32 = 8;
const TOP_CHILDREN_LIMIT: u32 = 100;
/// Recursion guard against pathological nesting. Deeper trees are marked
/// incomplete rather than risking the stack.
const RECURSION_LIMIT: u32 = 256;
const SCANNER_NAME: &str = "Storage explorer";

// ─── Root validation ──────────────────────────────────────────────

/// Validate and canonicalise a user-supplied root for `mode`.
///   - must be absolute, exist, and be a directory (symlinks resolved);
///   - `ExternalDrive` must be on a removable/secondary mount:
///       macOS `/Volumes/<name>` (the boot volume resolves to `/` and is
///       rejected), Linux `/media`, `/mnt`, `/run/media`, Windows a drive
///       other than the one holding the home folder.
pub fn validate_scan_root(mode: ScanMode, raw: &str) -> Result<PathBuf, String> {
    let p = Path::new(raw);
    if raw.trim().is_empty() || !p.is_absolute() {
        return Err(format!("Root must be an absolute path, got {:?}.", raw));
    }
    let canon = std::fs::canonicalize(p).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => format!("{} does not exist.", raw),
        std::io::ErrorKind::PermissionDenied => {
            format!("{} can't be read — grant access in Privacy & Security.", raw)
        }
        _ => format!("{} can't be opened: {}", raw, e),
    })?;
    if !canon.is_dir() {
        return Err(format!("{} is not a folder.", canon.display()));
    }
    if mode == ScanMode::ExternalDrive && !is_external_mount(&canon) {
        return Err(format!(
            "{} is not on an external drive. Use Custom folder for folders on this Mac.",
            canon.display()
        ));
    }
    Ok(canon)
}

#[cfg(target_os = "macos")]
fn is_external_mount(p: &Path) -> bool {
    p.starts_with("/Volumes") && p.components().count() >= 3
}

#[cfg(target_os = "windows")]
fn is_external_mount(p: &Path) -> bool {
    let first = |q: &Path| q.components().next().map(|c| c.as_os_str().to_ascii_lowercase());
    first(p).is_some() && first(p) != first(&platform::home())
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn is_external_mount(p: &Path) -> bool {
    ["/media", "/mnt", "/run/media"]
        .iter()
        .any(|m| p.starts_with(m) && p.components().count() > Path::new(m).components().count())
}

// ─── Tree building ────────────────────────────────────────────────

#[derive(Debug, Clone, Copy)]
pub struct ExploreOptions {
    pub max_depth: u32,
    pub top_children: u32,
}

impl Default for ExploreOptions {
    fn default() -> Self {
        Self { max_depth: DEFAULT_MAX_DEPTH, top_children: DEFAULT_TOP_CHILDREN }
    }
}

impl ExploreOptions {
    pub fn clamped(max_depth: Option<u32>, top_children: Option<u32>) -> Self {
        Self {
            max_depth: max_depth.unwrap_or(DEFAULT_MAX_DEPTH).min(MAX_DEPTH_LIMIT),
            top_children: top_children.unwrap_or(DEFAULT_TOP_CHILDREN).clamp(1, TOP_CHILDREN_LIMIT),
        }
    }
}

struct Walk<'a> {
    ctx: &'a ScanContext,
    opts: ExploreOptions,
    root_dev: Option<u64>,
    seen_inodes: HashSet<(u64, u64)>,
    totals: StorageTotals,
    visited: u64,
}

#[cfg(unix)]
fn dev_of(md: &std::fs::Metadata) -> Option<u64> {
    use std::os::unix::fs::MetadataExt;
    Some(md.dev())
}

#[cfg(not(unix))]
fn dev_of(_md: &std::fs::Metadata) -> Option<u64> {
    None
}

fn name_of(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| p.to_string_lossy().into_owned())
}

fn is_package(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    library_kind(name).is_some()
        || [".app", ".bundle", ".framework", ".plugin", ".kext", ".xcarchive", ".pkg"]
            .iter()
            .any(|s| n.ends_with(s))
}

fn leaf(path: &Path, kind: StorageNodeKind) -> StorageNode {
    StorageNode {
        name: name_of(path),
        path: path.to_string_lossy().into_owned(),
        kind,
        apparent_bytes: 0,
        allocated_bytes: 0,
        file_count: 0,
        dir_count: 0,
        incomplete: false,
        permission_denied: false,
        children: Vec::new(),
        children_omitted: false,
    }
}

impl<'a> Walk<'a> {
    fn tick(&mut self) {
        self.visited += 1;
        if self.visited % 10_000 == 0 {
            self.ctx.emit_progress(SCANNER_NAME, self.visited as usize, false);
        }
    }

    /// Account one regular file; returns the node.
    fn file_node(&mut self, path: &Path, md: &std::fs::Metadata) -> StorageNode {
        let st = file_stat(md);
        let mut n = leaf(path, StorageNodeKind::File);
        n.file_count = 1;
        if let Some(k) = st.link_key {
            if !self.seen_inodes.insert(k) {
                self.totals.hard_links_collapsed += 1;
                return n; // already counted under another name
            }
        }
        n.apparent_bytes = st.size;
        n.allocated_bytes = st.allocated;
        n
    }

    /// Build the node for directory `path`. `depth` is its depth below root.
    fn dir_node(&mut self, path: &Path, depth: u32, kind: StorageNodeKind) -> StorageNode {
        let mut node = leaf(path, kind);
        node.dir_count = 1;
        let rd = match std::fs::read_dir(path) {
            Ok(r) => r,
            Err(e) => {
                node.incomplete = true;
                if e.kind() == std::io::ErrorKind::PermissionDenied {
                    node.permission_denied = true;
                    self.totals.dirs_skipped_permission += 1;
                    self.ctx.note_permission_denied();
                } else {
                    self.ctx.note_skipped_other();
                }
                return node;
            }
        };
        if depth >= RECURSION_LIMIT {
            node.incomplete = true;
            return node;
        }
        let is_pkg = kind == StorageNodeKind::Package;
        let mut kids: Vec<StorageNode> = Vec::new();
        for entry in rd {
            if self.ctx.is_cancelled() {
                node.incomplete = true;
                break;
            }
            let entry = match entry {
                Ok(e) => e,
                Err(_) => {
                    node.incomplete = true;
                    continue;
                }
            };
            self.tick();
            let p = entry.path();
            let md = match std::fs::symlink_metadata(&p) {
                Ok(m) => m,
                Err(_) => {
                    node.incomplete = true;
                    continue;
                }
            };
            let ft = md.file_type();
            let child = if ft.is_symlink() {
                leaf(&p, StorageNodeKind::Other)
            } else if ft.is_dir() {
                match (self.root_dev, dev_of(&md)) {
                    (Some(r), Some(d)) if r != d => {
                        self.totals.mount_points_skipped += 1;
                        leaf(&p, StorageNodeKind::MountPoint)
                    }
                    _ => {
                        let k = if !is_pkg && is_package(&name_of(&p)) {
                            StorageNodeKind::Package
                        } else {
                            StorageNodeKind::Directory
                        };
                        self.dir_node(&p, depth + 1, k)
                    }
                }
            } else if ft.is_file() {
                self.file_node(&p, &md)
            } else {
                leaf(&p, StorageNodeKind::Other)
            };
            node.apparent_bytes += child.apparent_bytes;
            node.allocated_bytes += child.allocated_bytes;
            node.file_count += child.file_count;
            node.dir_count += child.dir_count;
            node.incomplete |= child.incomplete;
            kids.push(child);
        }

        // Packages are leaves; below max_depth children are summarised away.
        if is_pkg || kids.is_empty() {
            return node;
        }
        if depth >= self.opts.max_depth {
            node.children_omitted = true;
            return node;
        }
        kids.sort_by(|a, b| {
            b.allocated_bytes
                .cmp(&a.allocated_bytes)
                .then(b.apparent_bytes.cmp(&a.apparent_bytes))
                .then(a.name.cmp(&b.name))
        });
        let keep = self.opts.top_children as usize;
        if kids.len() > keep {
            let rest = kids.split_off(keep);
            let mut agg = leaf(path, StorageNodeKind::Aggregate);
            agg.name = format!("{} smaller items", rest.len());
            for r in &rest {
                agg.apparent_bytes += r.apparent_bytes;
                agg.allocated_bytes += r.allocated_bytes;
                agg.file_count += r.file_count;
                agg.dir_count += r.dir_count;
                agg.incomplete |= r.incomplete;
            }
            kids.push(agg);
        }
        node.children = kids;
        node
    }
}

/// Explore `root` (already validated). Never panics on unreadable input.
pub fn explore(ctx: &ScanContext, root: &Path, opts: ExploreOptions) -> StorageExplorerReport {
    let root_md = std::fs::symlink_metadata(root).ok();
    let mut w = Walk {
        ctx,
        opts,
        root_dev: root_md.as_ref().and_then(dev_of),
        seen_inodes: HashSet::new(),
        totals: StorageTotals::default(),
        visited: 0,
    };
    let tree = match &root_md {
        Some(md) if md.is_dir() => w.dir_node(root, 0, StorageNodeKind::Directory),
        Some(md) if md.is_file() => w.file_node(root, md),
        _ => {
            let mut n = leaf(root, StorageNodeKind::Directory);
            n.incomplete = true;
            n
        }
    };
    w.totals.apparent_bytes = tree.apparent_bytes;
    w.totals.allocated_bytes = tree.allocated_bytes;
    w.totals.file_count = tree.file_count;
    w.totals.dir_count = tree.dir_count;
    ctx.coverage.paths_inspected.fetch_add(w.visited as usize, Ordering::Relaxed);
    ctx.coverage.bytes_accounted.fetch_add(tree.allocated_bytes, Ordering::Relaxed);
    ctx.emit_progress(SCANNER_NAME, w.visited as usize, true);

    StorageExplorerReport {
        generated_at: chrono::Utc::now(),
        platform: std::env::consts::OS.into(),
        root: root.to_string_lossy().into_owned(),
        volume: platform::volume_stats_for(root),
        max_depth: opts.max_depth,
        top_children: opts.top_children,
        tree,
        totals: w.totals,
        cancelled: ctx.is_cancelled(),
        coverage: ctx.coverage_snapshot(vec!["storage-explorer".into()], ctx.is_cancelled()),
    }
}

// ─── Tests ────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::io::Write;

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("mc-store-{}-{}", tag, uuid::Uuid::new_v4()));
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn write(path: &Path, n: usize) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::File::create(path).unwrap().write_all(&vec![1u8; n]).unwrap();
    }

    /// Recursively assert each node's totals equal the sum of its children.
    fn assert_sums(n: &StorageNode) {
        if n.children.is_empty() {
            return;
        }
        let a: u64 = n.children.iter().map(|c| c.apparent_bytes).sum();
        let l: u64 = n.children.iter().map(|c| c.allocated_bytes).sum();
        let f: u64 = n.children.iter().map(|c| c.file_count).sum();
        let d: u64 = n.children.iter().map(|c| c.dir_count).sum();
        assert_eq!(n.apparent_bytes, a, "apparent sum at {}", n.path);
        assert_eq!(n.allocated_bytes, l, "allocated sum at {}", n.path);
        assert_eq!(n.file_count, f, "file count at {}", n.path);
        assert_eq!(n.dir_count, d + 1, "dir count at {}", n.path);
        n.children.iter().for_each(assert_sums);
    }

    #[test]
    fn totals_sum_through_trimming_and_depth_limits() {
        let d = tmp("sum");
        for i in 0..20 {
            write(&d.join(format!("a/f{:02}.bin", i)), 1000 + i * 10);
        }
        write(&d.join("b/c/d/e/deep.bin"), 50_000);
        write(&d.join("top.bin"), 7);

        let ctx = ScanContext::for_tests();
        let r = explore(&ctx, &d, ExploreOptions { max_depth: 2, top_children: 5 });
        assert_eq!(r.totals.file_count, 22);
        assert_eq!(r.totals.apparent_bytes, 20 * 1000 + (0..20).map(|i| i * 10).sum::<usize>() as u64 + 50_007);
        assert_sums(&r.tree);

        let a = r.tree.children.iter().find(|c| c.name == "a").unwrap();
        assert_eq!(a.children.len(), 6, "top 5 + aggregate");
        let agg = a.children.last().unwrap();
        assert_eq!(agg.kind, StorageNodeKind::Aggregate);
        assert_eq!(agg.file_count, 15);
        assert_eq!(a.children[0].name, "f19.bin", "largest first");

        let c = &r.tree.children.iter().find(|c| c.name == "b").unwrap().children[0];
        assert_eq!(c.name, "c");
        assert!(c.children.is_empty() && c.children_omitted, "depth 2 trims below");
        assert_eq!(c.apparent_bytes, 50_000, "but sizes still cover the subtree");
        assert!(!r.tree.incomplete);
        fs::remove_dir_all(d).ok();
    }

    #[cfg(unix)]
    #[test]
    fn hard_links_once_symlinks_not_followed_sparse_allocated_lower() {
        let d = tmp("links");
        let outside = tmp("links-out");
        write(&outside.join("big.bin"), 200_000);
        std::os::unix::fs::symlink(&outside, d.join("link-to-outside")).unwrap();
        write(&d.join("x.bin"), 10_000);
        fs::hard_link(d.join("x.bin"), d.join("x-hard.bin")).unwrap();
        let sparse = fs::File::create(d.join("sparse.img")).unwrap();
        sparse.set_len(5_000_000).unwrap();
        drop(sparse);

        let ctx = ScanContext::for_tests();
        let r = explore(&ctx, &d, ExploreOptions::default());
        assert_eq!(r.totals.hard_links_collapsed, 1);
        assert_eq!(r.totals.apparent_bytes, 10_000 + 5_000_000, "symlink target not counted");
        let link = r.tree.children.iter().find(|c| c.name == "link-to-outside").unwrap();
        assert_eq!(link.kind, StorageNodeKind::Other);
        let sp = r.tree.children.iter().find(|c| c.name == "sparse.img").unwrap();
        assert!(sp.allocated_bytes < sp.apparent_bytes, "sparse file allocates less");
        assert_sums(&r.tree);
        fs::remove_dir_all(d).ok();
        fs::remove_dir_all(outside).ok();
    }

    #[test]
    fn packages_are_single_leaves() {
        let d = tmp("pkg");
        write(&d.join("Some.app/Contents/MacOS/bin"), 3000);
        write(&d.join("Some.app/Contents/Resources/a.png"), 2000);
        write(&d.join("Photos Library.photoslibrary/originals/x.heic"), 4000);
        let ctx = ScanContext::for_tests();
        let r = explore(&ctx, &d, ExploreOptions { max_depth: 5, top_children: 10 });
        let app = r.tree.children.iter().find(|c| c.name == "Some.app").unwrap();
        assert_eq!(app.kind, StorageNodeKind::Package);
        assert!(app.children.is_empty());
        assert_eq!((app.apparent_bytes, app.file_count), (5000, 2));
        let lib = r.tree.children.iter().find(|c| c.name.ends_with(".photoslibrary")).unwrap();
        assert_eq!(lib.kind, StorageNodeKind::Package);
        fs::remove_dir_all(d).ok();
    }

    #[test]
    fn cancellation_marks_tree_incomplete() {
        let d = tmp("cancel");
        for i in 0..50 {
            write(&d.join(format!("f{}.bin", i)), 10);
        }
        let ctx = ScanContext::for_tests();
        ctx.cancel.store(true, Ordering::Relaxed);
        let r = explore(&ctx, &d, ExploreOptions::default());
        assert!(r.cancelled);
        assert!(r.tree.incomplete);
        assert!(r.totals.file_count < 50);
        fs::remove_dir_all(d).ok();
    }

    #[test]
    fn root_validation() {
        let d = tmp("validate");
        write(&d.join("file.txt"), 5);
        let ok = validate_scan_root(ScanMode::CustomFolder, d.to_str().unwrap()).unwrap();
        assert_eq!(ok, fs::canonicalize(&d).unwrap());
        assert!(validate_scan_root(ScanMode::CustomFolder, "relative/path").is_err());
        assert!(validate_scan_root(ScanMode::CustomFolder, "").is_err());
        assert!(validate_scan_root(ScanMode::CustomFolder, d.join("nope").to_str().unwrap()).is_err());
        assert!(validate_scan_root(ScanMode::CustomFolder, d.join("file.txt").to_str().unwrap()).is_err());
        // A temp folder on the system disk is not an external drive.
        let err = validate_scan_root(ScanMode::ExternalDrive, d.to_str().unwrap()).unwrap_err();
        assert!(err.contains("not on an external drive"), "{}", err);
        fs::remove_dir_all(d).ok();
    }

    #[test]
    fn options_are_clamped() {
        let o = ExploreOptions::clamped(Some(99), Some(0));
        assert_eq!((o.max_depth, o.top_children), (MAX_DEPTH_LIMIT, 1));
        let o = ExploreOptions::clamped(None, Some(10_000));
        assert_eq!((o.max_depth, o.top_children), (DEFAULT_MAX_DEPTH, TOP_CHILDREN_LIMIT));
    }
}

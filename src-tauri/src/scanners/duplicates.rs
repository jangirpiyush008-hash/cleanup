// Phase 8a: Exact duplicate engine.
//
// Five-stage pipeline per spec:
//   1. Group by (size, file_type). Unique sizes are discarded without
//      opening anything.
//   2. Partial fingerprint — SHA-256 of the first 64 KB + last 64 KB (whole
//      file if ≤ 128 KB). Cheap rejection of same-size different files.
//   3. Full streaming SHA-256 with a 64 KB buffer. Files are never loaded
//      whole into memory.
//   4. Optional byte-for-byte verification of every member against the
//      first, after the SHA-256 match.
//   5. Hard-link detection via (st_dev, st_ino), done up front: links to
//      one inode collapse into a single candidate (aliases are reported but
//      never counted as reclaimable — deleting a hard link frees nothing).
//
// Hard rules enforced:
//   - READ-ONLY. Files are opened read-only for hashing; nothing is written,
//     moved, or deleted. Produces no `ScanItem`s; not in `all_scanners()`.
//   - NEVER FORCES A CLOUD DOWNLOAD. iCloud / OneDrive placeholders (Phase 7
//     detection) are skipped before any open().
//   - EVERY COPY IS PROTECTED. Duplicates in personal folders are personal
//     data. The engine only *suggests* a copy to keep, biased to stability:
//     the oldest copy outside Downloads / Desktop. The user decides.
//   - LIBRARY PACKAGES (Photos, iMovie, Final Cut, …), `.app` bundles,
//     `node_modules`, `.git`, `.Trash` are never entered. Symlinks are never
//     followed.
//   - HONEST COVERAGE. Root status + per-root denied sub-dir counts; files
//     that vanish or refuse to open mid-scan are counted, not hidden.
//
// Deferred: persistent fingerprint cache (needs SQLite — Phase 11/12) and
// perceptual near-duplicates (Phase 8b).

use crate::models::{
    DuplicateClass, DuplicateFile, DuplicateGroup, DuplicateReport, DuplicateRootReport,
    DuplicateStats,
};
use crate::platform;
use crate::scanners::photo_library::{file_stat, is_skipped_dir, library_kind};
use crate::scanners::ScanContext;
use rayon::prelude::*;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

const CHUNK: usize = 64 * 1024;
const SCANNER_NAME: &str = "Duplicates";
const REASON_PERSONAL: &str =
    "Personal file. Mac Cleaner never deletes personal files — review duplicates in Finder / Explorer.";

/// Default minimum size. Duplicates below 1 MB are rarely worth a user's
/// attention and dominate hashing time on large trees.
pub const DEFAULT_MIN_SIZE: u64 = 1024 * 1024;
/// Max groups returned to the UI (stats still cover all of them).
pub const MAX_GROUPS: usize = 500;

#[derive(Debug, Clone)]
pub struct DupRoot {
    pub label: String,
    pub path: PathBuf,
}

#[derive(Debug, Clone)]
pub struct DupOptions {
    pub min_size: u64,
    /// Run stage 4 (byte-for-byte compare) after SHA-256 match.
    pub verify_bytes: bool,
    pub max_groups: usize,
}

impl Default for DupOptions {
    fn default() -> Self {
        Self { min_size: DEFAULT_MIN_SIZE, verify_bytes: false, max_groups: MAX_GROUPS }
    }
}

/// Personal folders where user-made duplicates accumulate.
pub fn default_roots() -> Vec<DupRoot> {
    let home = platform::home();
    #[cfg(target_os = "macos")]
    let video_dir = "Movies";
    #[cfg(not(target_os = "macos"))]
    let video_dir = "Videos";
    ["Downloads", "Desktop", "Documents", "Pictures", video_dir, "Music"]
        .iter()
        .map(|d| DupRoot { label: (*d).into(), path: home.join(d) })
        .collect()
}

pub fn build(ctx: &ScanContext, min_size: Option<u64>) -> DuplicateReport {
    let opts = DupOptions { min_size: min_size.unwrap_or(DEFAULT_MIN_SIZE), ..Default::default() };
    build_with(ctx, &default_roots(), &opts)
}

// ─── Candidate collection (stage 0 + stage 5) ─────────────────────

#[derive(Clone)]
struct Candidate {
    path: PathBuf,
    root_label: String,
    size: u64,
    ext: String,
    modified: Option<std::time::SystemTime>,
    aliases: Vec<String>,
}

fn is_permission(e: &std::io::Error) -> bool {
    e.kind() == std::io::ErrorKind::PermissionDenied
}

fn collect(
    ctx: &ScanContext,
    root: &DupRoot,
    opts: &DupOptions,
    out: &mut Vec<Candidate>,
    by_inode: &mut HashMap<(u64, u64), usize>,
    seen_paths: &mut HashSet<PathBuf>,
    stats: &mut DuplicateStats,
) -> DuplicateRootReport {
    let mut report = DuplicateRootReport {
        label: root.label.clone(),
        path: root.path.to_string_lossy().into_owned(),
        status: "scanned".into(),
        files_considered: 0,
        subpaths_skipped_permission: 0,
    };

    match std::fs::read_dir(&root.path) {
        Ok(_) => {}
        Err(e) if is_permission(&e) => {
            ctx.note_permission_denied();
            report.status = "skipped-permission".into();
            return report;
        }
        Err(_) => {
            report.status = "missing".into();
            return report;
        }
    }

    // Phase 14: stay on one disk and never read inside mail, messages,
    // keychains or credential folders, even under a user-chosen root.
    let mut it = walkdir::WalkDir::new(&root.path)
        .follow_links(false)
        .same_file_system(true)
        .into_iter()
        .filter_entry(|e| !crate::safety::protected_paths::ProtectedPaths::is_content_off_limits(e.path()));
    loop {
        if ctx.is_cancelled() {
            report.status = "cancelled".into();
            break;
        }
        let entry = match it.next() {
            None => break,
            Some(Ok(e)) => e,
            Some(Err(e)) => {
                if e.io_error().map(is_permission).unwrap_or(false) {
                    report.subpaths_skipped_permission += 1;
                    ctx.note_permission_denied();
                } else {
                    ctx.note_skipped_other();
                }
                continue;
            }
        };
        let ft = entry.file_type();
        if ft.is_symlink() {
            continue;
        }
        if ft.is_dir() {
            if entry.depth() > 0 {
                let name = entry.file_name().to_string_lossy();
                if library_kind(&name).is_some() || is_skipped_dir(&name) {
                    it.skip_current_dir();
                }
            }
            continue;
        }
        if !ft.is_file() {
            continue;
        }
        ctx.note_discovered(1);

        let md = match entry.metadata() {
            Ok(m) => m,
            Err(_) => {
                stats.skipped_unreadable += 1;
                continue;
            }
        };
        if md.len() < opts.min_size.max(1) {
            continue;
        }
        // Overlapping roots must not produce self-duplicates.
        if !seen_paths.insert(entry.path().to_path_buf()) {
            continue;
        }
        let st = file_stat(&md);
        if st.placeholder {
            stats.skipped_cloud_placeholders += 1;
            continue;
        }
        let path_str = entry.path().to_string_lossy().into_owned();
        if let Some(key) = st.link_key {
            if let Some(&idx) = by_inode.get(&key) {
                out[idx].aliases.push(path_str);
                stats.hard_links_collapsed += 1;
                continue;
            }
            by_inode.insert(key, out.len());
        }

        report.files_considered += 1;
        out.push(Candidate {
            path: entry.path().to_path_buf(),
            root_label: root.label.clone(),
            size: st.size,
            ext: entry
                .path()
                .extension()
                .map(|e| e.to_string_lossy().to_ascii_lowercase())
                .unwrap_or_default(),
            modified: md.modified().ok(),
            aliases: Vec::new(),
        });
    }

    if report.status == "scanned" && report.subpaths_skipped_permission > 0 {
        report.status = "partial".into();
    }
    report
}

// ─── Hashing (stages 2–4) ─────────────────────────────────────────

/// SHA-256 of the first and last 64 KB (whole file if ≤ 128 KB).
fn partial_fingerprint(path: &Path, size: u64) -> std::io::Result<[u8; 32]> {
    let mut f = File::open(path)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; CHUNK];
    if size <= (2 * CHUNK) as u64 {
        loop {
            let n = f.read(&mut buf)?;
            if n == 0 {
                break;
            }
            h.update(&buf[..n]);
        }
    } else {
        f.read_exact(&mut buf)?;
        h.update(&buf);
        f.seek(SeekFrom::Start(size - CHUNK as u64))?;
        f.read_exact(&mut buf)?;
        h.update(&buf);
    }
    Ok(h.finalize().into())
}

/// Streaming SHA-256, 64 KB at a time. Fails if the file length changed
/// since it was stat'ed (being written to) — such files are not reported.
fn full_sha256(path: &Path, expected_size: u64, ctx: &ScanContext) -> std::io::Result<[u8; 32]> {
    let mut f = File::open(path)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; CHUNK];
    let mut total: u64 = 0;
    loop {
        if ctx.is_cancelled() {
            return Err(std::io::Error::new(std::io::ErrorKind::Interrupted, "cancelled"));
        }
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        total += n as u64;
        h.update(&buf[..n]);
    }
    if total != expected_size {
        return Err(std::io::Error::new(std::io::ErrorKind::Other, "size changed during hash"));
    }
    Ok(h.finalize().into())
}

/// Stage 4: byte-for-byte equality.
fn bytes_equal(a: &Path, b: &Path) -> std::io::Result<bool> {
    let mut fa = File::open(a)?;
    let mut fb = File::open(b)?;
    let mut ba = vec![0u8; CHUNK];
    let mut bb = vec![0u8; CHUNK];
    loop {
        let na = read_full(&mut fa, &mut ba)?;
        let nb = read_full(&mut fb, &mut bb)?;
        if na != nb || ba[..na] != bb[..nb] {
            return Ok(false);
        }
        if na == 0 {
            return Ok(true);
        }
    }
}

fn read_full(f: &mut File, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut filled = 0;
    while filled < buf.len() {
        let n = f.read(&mut buf[filled..])?;
        if n == 0 {
            break;
        }
        filled += n;
    }
    Ok(filled)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{:02x}", b)).collect()
}

/// Regroup `groups` by a per-file key computed in parallel; keep only
/// buckets with ≥ 2 members. Files whose key fails are counted unreadable.
fn refine<K, F>(
    groups: Vec<Vec<usize>>,
    key: F,
    unreadable: &AtomicU64,
) -> Vec<(K, Vec<usize>)>
where
    K: std::hash::Hash + Eq + Send + Clone,
    F: Fn(usize) -> std::io::Result<K> + Sync,
{
    groups
        .into_par_iter()
        .flat_map_iter(|g| {
            let keyed: Vec<(usize, std::io::Result<K>)> =
                g.into_iter().map(|i| (i, key(i))).collect();
            let mut buckets: HashMap<K, Vec<usize>> = HashMap::new();
            for (i, k) in keyed {
                match k {
                    Ok(k) => buckets.entry(k).or_default().push(i),
                    Err(_) => {
                        unreadable.fetch_add(1, Ordering::Relaxed);
                    }
                }
            }
            buckets.into_iter().filter(|(_, v)| v.len() >= 2).collect::<Vec<_>>()
        })
        .collect()
}

// ─── Keep-suggestion ──────────────────────────────────────────────

/// Paths in transient places are the worst candidates to keep.
fn is_volatile(path: &Path) -> bool {
    path.components().any(|c| {
        let s = c.as_os_str().to_string_lossy().to_ascii_lowercase();
        s == "downloads" || s == "desktop"
    })
}

/// Oldest copy outside Downloads / Desktop; else oldest overall.
/// Ties → shortest path, then lexicographic. Recommendation only.
fn suggest_keep(files: &[Candidate]) -> (usize, &'static str) {
    let pick = |only_stable: bool| {
        files
            .iter()
            .enumerate()
            .filter(|(_, c)| !only_stable || !is_volatile(&c.path))
            .min_by(|(_, a), (_, b)| {
                a.modified
                    .cmp(&b.modified)
                    .then(a.path.as_os_str().len().cmp(&b.path.as_os_str().len()))
                    .then(a.path.cmp(&b.path))
            })
            .map(|(i, _)| i)
    };
    match pick(true) {
        Some(i) => (i, "Suggestion only: oldest copy outside Downloads / Desktop. You decide."),
        None => (
            pick(false).unwrap_or(0),
            "Suggestion only: every copy is in Downloads / Desktop — oldest shown. You decide.",
        ),
    }
}

// ─── Public entry ─────────────────────────────────────────────────

pub fn build_with(ctx: &ScanContext, roots: &[DupRoot], opts: &DupOptions) -> DuplicateReport {
    let mut stats = DuplicateStats::default();
    let mut cands: Vec<Candidate> = Vec::new();
    let mut by_inode = HashMap::new();
    let mut seen_paths = HashSet::new();

    let root_reports: Vec<DuplicateRootReport> = roots
        .iter()
        .map(|r| collect(ctx, r, opts, &mut cands, &mut by_inode, &mut seen_paths, &mut stats))
        .collect();
    stats.files_considered = cands.len() as u64;
    ctx.emit_progress(SCANNER_NAME, 0, false);

    // Stage 1: (size, type).
    let mut s1: HashMap<(u64, &str), Vec<usize>> = HashMap::new();
    for (i, c) in cands.iter().enumerate() {
        s1.entry((c.size, c.ext.as_str())).or_default().push(i);
    }
    let s1: Vec<Vec<usize>> = s1.into_values().filter(|v| v.len() >= 2).collect();
    stats.stage1_candidates = s1.iter().map(|g| g.len() as u64).sum();

    let unreadable = AtomicU64::new(0);
    let bytes_hashed = AtomicU64::new(0);

    // Stage 2: head + tail fingerprint.
    let s2 = refine(
        s1,
        |i| {
            if ctx.is_cancelled() {
                return Err(std::io::Error::new(std::io::ErrorKind::Interrupted, "cancelled"));
            }
            partial_fingerprint(&cands[i].path, cands[i].size)
        },
        &unreadable,
    );
    stats.stage2_candidates = s2.iter().map(|(_, g)| g.len() as u64).sum();
    ctx.emit_progress(SCANNER_NAME, stats.stage2_candidates as usize, false);

    // Stage 3: full streaming SHA-256.
    let s3 = refine(
        s2.into_iter().map(|(_, g)| g).collect(),
        |i| {
            let r = full_sha256(&cands[i].path, cands[i].size, ctx);
            if r.is_ok() {
                bytes_hashed.fetch_add(cands[i].size, Ordering::Relaxed);
            }
            r
        },
        &unreadable,
    );
    stats.stage3_hashed = s3.iter().map(|(_, g)| g.len() as u64).sum();

    // Stage 4 (optional) + group assembly.
    let mut groups: Vec<DuplicateGroup> = Vec::new();
    for (hash, mut members) in s3 {
        members.sort_by(|a, b| cands[*a].path.cmp(&cands[*b].path));
        let mut verified = false;
        if opts.verify_bytes {
            let first = members[0];
            let before = members.len();
            let mut kept = vec![first];
            for &m in &members[1..] {
                match bytes_equal(&cands[first].path, &cands[m].path) {
                    Ok(true) => kept.push(m),
                    Ok(false) => stats.verify_mismatches += 1,
                    Err(_) => {
                        unreadable.fetch_add(1, Ordering::Relaxed);
                    }
                }
            }
            if kept.len() < 2 {
                continue;
            }
            verified = kept.len() == before;
            members = kept;
        }

        let owned: Vec<Candidate> = members.iter().map(|&i| cands[i].clone()).collect();
        let (keep, why) = suggest_keep(&owned);
        let size = owned[0].size;
        let n = owned.len() as u64;
        groups.push(DuplicateGroup {
            sha256: hex(&hash),
            size_bytes: size,
            file_type: owned[0].ext.clone(),
            files: owned
                .into_iter()
                .map(|c| DuplicateFile {
                    path: c.path.to_string_lossy().into_owned(),
                    root_label: c.root_label,
                    size_bytes: c.size,
                    last_modified: c.modified.map(Into::into),
                    hard_link_aliases: c.aliases,
                    class: DuplicateClass::Protected,
                    reason: REASON_PERSONAL.into(),
                })
                .collect(),
            reclaimable_bytes: size * (n - 1),
            suggested_keep: Some(keep),
            suggestion_reason: why.into(),
            verified_byte_equal: verified,
        });
    }

    groups.sort_by(|a, b| {
        b.reclaimable_bytes.cmp(&a.reclaimable_bytes).then_with(|| a.sha256.cmp(&b.sha256))
    });
    stats.groups = groups.len() as u64;
    stats.duplicate_files = groups.iter().map(|g| g.files.len() as u64).sum();
    stats.reclaimable_bytes = groups.iter().map(|g| g.reclaimable_bytes).sum();
    stats.skipped_unreadable += unreadable.load(Ordering::Relaxed);
    stats.bytes_hashed = bytes_hashed.load(Ordering::Relaxed);
    ctx.coverage.paths_inspected.fetch_add(stats.files_considered as usize, Ordering::Relaxed);
    ctx.coverage.bytes_accounted.fetch_add(stats.bytes_hashed, Ordering::Relaxed);

    let groups_truncated = groups.len() > opts.max_groups;
    groups.truncate(opts.max_groups);
    ctx.emit_progress(SCANNER_NAME, groups.len(), true);

    DuplicateReport {
        generated_at: chrono::Utc::now(),
        platform: std::env::consts::OS.into(),
        min_size_bytes: opts.min_size,
        roots: root_reports,
        groups,
        groups_truncated,
        stats,
        coverage: ctx.coverage_snapshot(vec!["duplicates".into()], ctx.is_cancelled()),
    }
}

// ─── Tests ────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::io::Write;

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("mc-dup-{}-{}", tag, uuid::Uuid::new_v4()));
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn write(path: &Path, bytes: &[u8]) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::File::create(path).unwrap().write_all(bytes).unwrap();
    }

    fn opts() -> DupOptions {
        DupOptions { min_size: 1, verify_bytes: true, max_groups: MAX_GROUPS }
    }

    fn run(dirs: &[(&str, &Path)], o: &DupOptions) -> DuplicateReport {
        let roots: Vec<DupRoot> =
            dirs.iter().map(|(l, p)| DupRoot { label: (*l).into(), path: p.to_path_buf() }).collect();
        build_with(&ScanContext::for_tests(), &roots, o)
    }

    #[test]
    fn same_name_different_content_not_duplicates() {
        let d = tmp("samename");
        write(&d.join("a/report.pdf"), &[1u8; 5000]);
        write(&d.join("b/report.pdf"), &[2u8; 5000]);
        let r = run(&[("Documents", &d)], &opts());
        assert!(r.groups.is_empty());
        assert_eq!(r.stats.stage1_candidates, 2, "same size+type reach stage 2");
        assert_eq!(r.stats.stage2_candidates, 0, "partial fingerprint separates them");
        fs::remove_dir_all(d).ok();
    }

    #[test]
    fn different_names_same_content_are_duplicates() {
        let d = tmp("diffname");
        let body: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8).collect();
        write(&d.join("x/holiday.mov"), &body);
        write(&d.join("y/holiday (1).mov"), &body);
        write(&d.join("z/IMG_0001.mov"), &body);
        write(&d.join("z/other.mov"), &[9u8; 10]);
        let r = run(&[("Movies", &d)], &opts());
        assert_eq!(r.groups.len(), 1);
        let g = &r.groups[0];
        assert_eq!(g.files.len(), 3);
        assert_eq!(g.reclaimable_bytes, 600_000);
        assert_eq!(g.file_type, "mov");
        assert!(g.verified_byte_equal);
        assert_eq!(g.sha256.len(), 64);
        assert_eq!(r.stats.reclaimable_bytes, 600_000);
        fs::remove_dir_all(d).ok();
    }

    #[test]
    fn same_head_and_tail_different_middle_are_split_by_full_hash() {
        let d = tmp("middle");
        let mut a = vec![5u8; 400_000];
        let mut b = a.clone();
        a[200_000] = 1;
        b[200_000] = 2;
        write(&d.join("a.bin"), &a);
        write(&d.join("b.bin"), &b);
        let r = run(&[("Downloads", &d)], &opts());
        assert_eq!(r.stats.stage2_candidates, 2, "head+tail identical");
        assert_eq!(r.stats.stage3_hashed, 0, "full SHA-256 differs → no bucket survives");
        assert!(r.groups.is_empty());
        fs::remove_dir_all(d).ok();
    }

    #[cfg(unix)]
    #[test]
    fn hard_links_counted_once() {
        let d = tmp("hardlink");
        write(&d.join("a.dat"), &[3u8; 4096]);
        fs::hard_link(d.join("a.dat"), d.join("a-link.dat")).unwrap();
        // Only one inode → not a duplicate.
        let r = run(&[("Documents", &d)], &opts());
        assert!(r.groups.is_empty(), "hard links to one inode are not duplicates");
        assert_eq!(r.stats.hard_links_collapsed, 1);

        // Add a real copy: group of 2 inodes, alias attached, reclaimable = 1 copy.
        write(&d.join("copy.dat"), &[3u8; 4096]);
        let r = run(&[("Documents", &d)], &opts());
        assert_eq!(r.groups.len(), 1);
        let g = &r.groups[0];
        assert_eq!(g.files.len(), 2);
        assert_eq!(g.reclaimable_bytes, 4096);
        assert_eq!(g.files.iter().map(|f| f.hard_link_aliases.len()).sum::<usize>(), 1);
        fs::remove_dir_all(d).ok();
    }

    #[cfg(unix)]
    #[test]
    fn cloud_placeholders_never_opened() {
        let d = tmp("cloud");
        for n in ["a.heic", "b.heic"] {
            let f = fs::File::create(d.join(n)).unwrap();
            f.set_len(2_000_000).unwrap(); // sparse: size > 0, zero blocks
        }
        let r = run(&[("Pictures", &d)], &opts());
        assert_eq!(r.stats.skipped_cloud_placeholders, 2);
        assert_eq!(r.stats.files_considered, 0);
        assert!(r.groups.is_empty());
        fs::remove_dir_all(d).ok();
    }

    #[test]
    fn every_copy_protected_and_keep_suggestion_avoids_downloads() {
        let d = tmp("suggest");
        let body = vec![8u8; 2048];
        write(&d.join("Downloads/song.mp3"), &body);
        write(&d.join("Projects/album/song.mp3"), &body);
        let r = run(&[("Home", &d)], &opts());
        assert_eq!(r.groups.len(), 1);
        let g = &r.groups[0];
        assert!(g.files.iter().all(|f| f.class == DuplicateClass::Protected));
        let keep = &g.files[g.suggested_keep.unwrap()];
        assert!(keep.path.contains("Projects"), "keep suggestion must avoid Downloads");
        assert!(g.suggestion_reason.starts_with("Suggestion only"));
        fs::remove_dir_all(d).ok();
    }

    #[test]
    fn min_size_and_file_type_respected() {
        let d = tmp("filters");
        write(&d.join("small1.txt"), &[1u8; 100]);
        write(&d.join("small2.txt"), &[1u8; 100]);
        write(&d.join("same.jpg"), &[4u8; 5000]);
        write(&d.join("same.png"), &[4u8; 5000]); // same bytes, different type
        let o = DupOptions { min_size: 1000, ..opts() };
        let r = run(&[("Pictures", &d)], &o);
        assert_eq!(r.stats.files_considered, 2, "small files below threshold ignored");
        assert_eq!(r.stats.stage1_candidates, 0, "different types never grouped");
        assert!(r.groups.is_empty());
        fs::remove_dir_all(d).ok();
    }

    #[test]
    fn overlapping_roots_do_not_self_duplicate_and_missing_root_reported() {
        let d = tmp("overlap");
        write(&d.join("inner/a.zip"), &[6u8; 3000]);
        let ghost = d.join("does-not-exist");
        let r = run(&[("Outer", &d), ("Inner", &d.join("inner")), ("Ghost", &ghost)], &opts());
        assert!(r.groups.is_empty());
        assert_eq!(r.stats.files_considered, 1);
        assert_eq!(r.roots[2].status, "missing");
        fs::remove_dir_all(d).ok();
    }

    #[test]
    fn library_packages_never_entered() {
        let d = tmp("lib");
        let body = vec![7u8; 4000];
        write(&d.join("Photos Library.photoslibrary/originals/a.heic"), &body);
        write(&d.join("export/a.heic"), &body);
        let r = run(&[("Pictures", &d)], &opts());
        assert!(r.groups.is_empty(), "copy inside a Photos library must not be paired");
        assert_eq!(r.stats.files_considered, 1);
        fs::remove_dir_all(d).ok();
    }
}

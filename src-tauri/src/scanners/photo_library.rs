// Phase 7: Photos + media intelligence.
//
// Informational, read-only view of the user's media: what kinds of media
// live in the media-heavy personal folders, how much space each format
// takes, which videos / photos are the biggest, which files are cloud-only
// placeholders, and how big each media library package (Photos, iMovie,
// Final Cut, …) is.
//
// Hard rules enforced:
//   - READ-ONLY, STAT-ONLY. We never open a media file, never decode an
//     image, never render a thumbnail, never read EXIF. File type comes
//     from the extension; size and placement come from `lstat`.
//   - LIBRARY PACKAGES ARE NEVER TRAVERSED FOR CONTENT. A `*.photoslibrary`
//     (and the other library packages below) is measured by a stat-only
//     byte sum and reported as one `MediaLibraryRecord`. Nothing inside it
//     becomes a `MediaFile`, is classified, or counts toward per-kind
//     totals. The walker calls `skip_current_dir()` on it.
//   - EVERYTHING IS PROTECTED. Media in personal folders is personal data
//     (same rule as `LargeFilesScanner`). This module produces no
//     `ScanItem`s and is not registered in `all_scanners()`; the user acts
//     on findings in Finder / Explorer.
//   - HONEST COVERAGE. Unreadable roots are `skipped-permission`, absent
//     roots are `missing`, sub-dirs that refuse access are counted per
//     root, and a library whose size could not be fully measured is
//     flagged `size_incomplete` / `permission_denied` — never "0 bytes".
//   - SYMLINKS ARE NEVER FOLLOWED. Hard links are counted once.

use crate::models::{
    MediaClass, MediaFile, MediaFormatTotals, MediaKind, MediaKindTotals, MediaLibraryRecord,
    MediaReport, MediaRootReport, MediaTotals,
};
use crate::platform;
use crate::scanners::ScanContext;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;

const TOP_N: usize = 20;
const PLACEHOLDER_SAMPLE: usize = 50;
const PROGRESS_EVERY: u64 = 5_000;
const SCANNER_NAME: &str = "Photos & media";

const REASON_PERSONAL: &str =
    "Personal media. Mac Cleaner never deletes personal files — open in Finder / Explorer to move or delete.";
const REASON_LIBRARY: &str =
    "Media library package. Managed by its app — never traversed, never deletable from here.";

/// One root to walk.
#[derive(Debug, Clone)]
pub struct MediaRoot {
    pub label: String,
    pub path: PathBuf,
}

/// The media-heavy personal folders for this platform.
pub fn default_roots() -> Vec<MediaRoot> {
    let home = platform::home();
    #[cfg(target_os = "macos")]
    let video_dir = "Movies";
    #[cfg(not(target_os = "macos"))]
    let video_dir = "Videos";
    ["Pictures", video_dir, "Downloads"]
        .iter()
        .map(|d| MediaRoot { label: (*d).into(), path: home.join(d) })
        .collect()
}

// ─── Classification tables ────────────────────────────────────────

/// Extension (lower-case) → (kind, canonical format label).
pub(crate) fn classify_extension(ext: &str) -> Option<(MediaKind, &'static str)> {
    use MediaKind::*;
    let r = match ext {
        "jpg" | "jpeg" | "jpe" => (Photo, "JPEG"),
        "png" => (Photo, "PNG"),
        "heic" => (Photo, "HEIC"),
        "heif" | "hif" => (Photo, "HEIF"),
        "tif" | "tiff" => (Photo, "TIFF"),
        "webp" => (Photo, "WebP"),
        "gif" => (Photo, "GIF"),
        "bmp" => (Photo, "BMP"),
        "avif" => (Photo, "AVIF"),
        // Camera RAW families.
        "dng" | "cr2" | "cr3" | "crw" | "nef" | "nrw" | "arw" | "srf" | "sr2" | "raf" | "orf"
        | "rw2" | "pef" | "srw" | "x3f" | "3fr" | "iiq" | "erf" | "mos" | "mrw" | "raw" => {
            (Photo, "RAW")
        }
        "mp4" => (Video, "MP4"),
        "m4v" => (Video, "M4V"),
        "mov" | "qt" => (Video, "MOV"),
        "mkv" => (Video, "MKV"),
        "avi" => (Video, "AVI"),
        "webm" => (Video, "WebM"),
        "mts" | "m2ts" => (Video, "AVCHD"),
        "3gp" => (Video, "3GP"),
        "wmv" => (Video, "WMV"),
        "flv" => (Video, "FLV"),
        "mpg" | "mpeg" => (Video, "MPEG"),
        "mp3" => (Audio, "MP3"),
        "m4a" => (Audio, "M4A"),
        "aac" => (Audio, "AAC"),
        "wav" => (Audio, "WAV"),
        "aif" | "aiff" => (Audio, "AIFF"),
        "flac" => (Audio, "FLAC"),
        "ogg" | "opus" => (Audio, "Ogg/Opus"),
        "wma" => (Audio, "WMA"),
        "caf" => (Audio, "CAF"),
        "pdf" => (Document, "PDF"),
        "psd" => (Document, "PSD"),
        "epub" => (Document, "EPUB"),
        _ => return None,
    };
    Some(r)
}

/// Directory name → (library_kind, label) if it is a media library package.
pub(crate) fn library_kind(dir_name: &str) -> Option<(&'static str, &'static str)> {
    let n = dir_name.to_ascii_lowercase();
    if n.ends_with(".photoslibrary") || n.ends_with(".migratedphotolibrary") {
        Some(("photos", "Photos library"))
    } else if n == "photo booth library" {
        Some(("photo-booth", "Photo Booth library"))
    } else if n.ends_with(".imovielibrary") {
        Some(("imovie", "iMovie library"))
    } else if n.ends_with(".fcpbundle") {
        Some(("final-cut", "Final Cut Pro library"))
    } else if n.ends_with(".aplibrary") {
        Some(("aperture", "Aperture library"))
    } else if n.ends_with(".tvlibrary") {
        Some(("tv", "TV library"))
    } else {
        None
    }
}

/// Directories that are never user media and would only add noise / time.
pub(crate) fn is_skipped_dir(dir_name: &str) -> bool {
    let n = dir_name.to_ascii_lowercase();
    n.ends_with(".app") || n == "node_modules" || n == ".git" || n == ".trash"
}

// ─── Cloud placeholder detection ──────────────────────────────────

/// macOS `SF_DATALESS` — file content has been evicted to the cloud.
const SF_DATALESS: u32 = 0x4000_0000;
/// macOS `UF_COMPRESSED` — decmpfs-compressed; may legitimately report
/// zero blocks while fully local, so it must not count as a placeholder.
const UF_COMPRESSED: u32 = 0x0000_0020;

/// Pure placeholder heuristic (Unix). A file is cloud-only if the kernel
/// says so (`SF_DATALESS`), or if it claims a non-zero size while
/// occupying zero blocks and is not transparently compressed.
pub fn is_cloud_placeholder(size: u64, blocks: u64, flags: u32) -> bool {
    if flags & SF_DATALESS != 0 {
        return true;
    }
    size > 0 && blocks == 0 && flags & UF_COMPRESSED == 0
}

/// What we need from `lstat`, gathered per-platform.
pub(crate) struct FileStat {
    pub(crate) size: u64,
    pub(crate) allocated: u64,
    pub(crate) placeholder: bool,
    /// (dev, ino) for files with more than one hard link; None otherwise.
    pub(crate) link_key: Option<(u64, u64)>,
}

#[cfg(unix)]
pub(crate) fn file_stat(md: &std::fs::Metadata) -> FileStat {
    use std::os::unix::fs::MetadataExt;
    #[cfg(target_os = "macos")]
    let flags = {
        use std::os::macos::fs::MetadataExt as MacExt;
        md.st_flags()
    };
    #[cfg(not(target_os = "macos"))]
    let flags = 0u32;
    let size = md.len();
    let blocks = md.blocks();
    FileStat {
        size,
        allocated: blocks.saturating_mul(512),
        placeholder: is_cloud_placeholder(size, blocks, flags),
        link_key: if md.nlink() > 1 { Some((md.dev(), md.ino())) } else { None },
    }
}

#[cfg(windows)]
pub(crate) fn file_stat(md: &std::fs::Metadata) -> FileStat {
    use std::os::windows::fs::MetadataExt;
    // OneDrive Files-On-Demand / offline attributes.
    const FILE_ATTRIBUTE_OFFLINE: u32 = 0x0000_1000;
    const FILE_ATTRIBUTE_RECALL_ON_OPEN: u32 = 0x0004_0000;
    const FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS: u32 = 0x0040_0000;
    let attrs = md.file_attributes();
    let size = md.len();
    let placeholder = size > 0
        && attrs
            & (FILE_ATTRIBUTE_OFFLINE
                | FILE_ATTRIBUTE_RECALL_ON_OPEN
                | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS)
            != 0;
    FileStat {
        size,
        // Allocation size needs an extra Win32 call per file; approximate.
        allocated: if placeholder { 0 } else { size },
        placeholder,
        link_key: None,
    }
}

#[cfg(not(any(unix, windows)))]
pub(crate) fn file_stat(md: &std::fs::Metadata) -> FileStat {
    FileStat { size: md.len(), allocated: md.len(), placeholder: false, link_key: None }
}

// ─── Public entry ─────────────────────────────────────────────────

pub fn build(ctx: &ScanContext) -> MediaReport {
    build_with_roots(ctx, &default_roots())
}

/// Same as `build` but over explicit roots. Used by tests; Phase 9 can
/// point it at `ctx.custom_root` for the CustomFolder / ExternalDrive modes.
pub fn build_with_roots(ctx: &ScanContext, roots: &[MediaRoot]) -> MediaReport {
    let mut acc = Accumulator::default();
    let mut root_reports = Vec::with_capacity(roots.len());

    for root in roots {
        root_reports.push(walk_root(ctx, root, &mut acc));
    }

    acc.finish(ctx, root_reports)
}

// ─── Accumulation ─────────────────────────────────────────────────

#[derive(Default)]
struct Accumulator {
    by_kind: HashMap<MediaKind, (u64, u64, u64)>, // count, size, allocated
    by_format: HashMap<&'static str, (MediaKind, u64, u64)>,
    videos: Vec<MediaFile>,
    photos: Vec<MediaFile>,
    placeholders: Vec<MediaFile>,
    placeholder_count: u64,
    placeholder_bytes: u64,
    libraries: Vec<MediaLibraryRecord>,
    seen_links: HashSet<(u64, u64)>,
    files_seen: u64,
}

impl Accumulator {
    fn add(&mut self, file: MediaFile, format: &'static str) {
        let k = self.by_kind.entry(file.kind).or_insert((0, 0, 0));
        k.0 += 1;
        k.1 += file.size_bytes;
        k.2 += file.allocated_bytes;

        let f = self.by_format.entry(format).or_insert((file.kind, 0, 0));
        f.1 += 1;
        f.2 += file.size_bytes;

        if file.cloud_placeholder {
            self.placeholder_count += 1;
            self.placeholder_bytes += file.size_bytes;
            push_bounded(&mut self.placeholders, file.clone(), PLACEHOLDER_SAMPLE);
        }
        match file.kind {
            MediaKind::Video => push_bounded(&mut self.videos, file, TOP_N),
            MediaKind::Photo => push_bounded(&mut self.photos, file, TOP_N),
            _ => {}
        }
    }

    fn finish(mut self, ctx: &ScanContext, roots: Vec<MediaRootReport>) -> MediaReport {
        let by_kind: Vec<MediaKindTotals> =
            [MediaKind::Photo, MediaKind::Video, MediaKind::Audio, MediaKind::Document]
                .into_iter()
                .map(|kind| {
                    let (file_count, size_bytes, allocated_bytes) =
                        self.by_kind.get(&kind).copied().unwrap_or((0, 0, 0));
                    MediaKindTotals { kind, file_count, size_bytes, allocated_bytes }
                })
                .collect();

        let mut by_format: Vec<MediaFormatTotals> = self
            .by_format
            .iter()
            .map(|(fmt, (kind, count, bytes))| MediaFormatTotals {
                format: (*fmt).into(),
                kind: *kind,
                file_count: *count,
                size_bytes: *bytes,
            })
            .collect();
        by_format.sort_by(|a, b| b.size_bytes.cmp(&a.size_bytes).then(a.format.cmp(&b.format)));

        finalize_top(&mut self.videos, TOP_N);
        finalize_top(&mut self.photos, TOP_N);
        finalize_top(&mut self.placeholders, PLACEHOLDER_SAMPLE);
        self.libraries.sort_by(|a, b| b.size_bytes.cmp(&a.size_bytes));

        let mut totals = MediaTotals::default();
        for k in &by_kind {
            totals.file_count += k.file_count;
            totals.size_bytes += k.size_bytes;
            totals.allocated_bytes += k.allocated_bytes;
        }
        // Phase 7 rule: every loose media file in a personal folder is Protected.
        totals.protected_bytes = totals.size_bytes;
        totals.cloud_placeholder_count = self.placeholder_count;
        totals.cloud_placeholder_bytes = self.placeholder_bytes;
        totals.library_bytes = self.libraries.iter().map(|l| l.size_bytes).sum();

        let coverage = ctx.coverage_snapshot(vec!["photo-library".into()], ctx.is_cancelled());

        MediaReport {
            generated_at: chrono::Utc::now(),
            platform: std::env::consts::OS.into(),
            roots,
            libraries: self.libraries,
            by_kind,
            by_format,
            largest_videos: self.videos,
            largest_photos: self.photos,
            cloud_placeholders: self.placeholders,
            totals,
            coverage,
        }
    }
}

/// Keep `v` bounded at ~2×cap without sorting on every push.
fn push_bounded(v: &mut Vec<MediaFile>, f: MediaFile, cap: usize) {
    v.push(f);
    if v.len() >= cap * 2 {
        finalize_top(v, cap);
    }
}

/// Largest first; ties broken by path for deterministic output.
fn finalize_top(v: &mut Vec<MediaFile>, cap: usize) {
    v.sort_by(|a, b| b.size_bytes.cmp(&a.size_bytes).then_with(|| a.path.cmp(&b.path)));
    v.truncate(cap);
}

// ─── Walking ──────────────────────────────────────────────────────

fn is_permission(e: &std::io::Error) -> bool {
    e.kind() == std::io::ErrorKind::PermissionDenied
}

fn walk_root(ctx: &ScanContext, root: &MediaRoot, acc: &mut Accumulator) -> MediaRootReport {
    let mut report = MediaRootReport {
        label: root.label.clone(),
        path: root.path.to_string_lossy().into_owned(),
        status: "scanned".into(),
        media_files: 0,
        media_bytes: 0,
        subpaths_skipped_permission: 0,
    };

    // Probe the root itself first so "unreadable" is never confused with
    // "empty" or "absent".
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
            if entry.depth() == 0 {
                continue;
            }
            let name = entry.file_name().to_string_lossy();
            if let Some((kind, label)) = library_kind(&name) {
                acc.libraries.push(measure_library(ctx, entry.path(), kind, label));
                it.skip_current_dir();
            } else if is_skipped_dir(&name) {
                it.skip_current_dir();
            }
            continue;
        }
        if !ft.is_file() {
            continue;
        }

        ctx.note_discovered(1);
        acc.files_seen += 1;
        if acc.files_seen % PROGRESS_EVERY == 0 {
            ctx.emit_progress(SCANNER_NAME, acc.files_seen as usize, false);
        }

        let Some(ext) = entry.path().extension().map(|e| e.to_string_lossy().to_ascii_lowercase())
        else {
            continue;
        };
        let Some((kind, format)) = classify_extension(&ext) else { continue };

        let md = match entry.metadata() {
            Ok(m) => m,
            Err(e) => {
                if e.io_error().map(is_permission).unwrap_or(false) {
                    ctx.note_permission_denied();
                } else {
                    ctx.note_skipped_other();
                }
                continue;
            }
        };
        let st = file_stat(&md);
        if let Some(key) = st.link_key {
            if !acc.seen_links.insert(key) {
                continue; // another hard link to a file already counted
            }
        }

        ctx.coverage.paths_inspected.fetch_add(1, Ordering::Relaxed);
        ctx.coverage.bytes_accounted.fetch_add(st.size, Ordering::Relaxed);
        report.media_files += 1;
        report.media_bytes += st.size;

        acc.add(MediaFile {
            path: entry.path().to_string_lossy().into_owned(),
            file_name: entry.file_name().to_string_lossy().into_owned(),
            kind,
            format: format.into(),
            size_bytes: st.size,
            allocated_bytes: st.allocated,
            last_modified: md.modified().ok().map(Into::into),
            cloud_placeholder: st.placeholder,
            root_label: root.label.clone(),
            class: MediaClass::Protected,
            reason: REASON_PERSONAL.into(),
        }, format);
    }

    if report.status == "scanned" && report.subpaths_skipped_permission > 0 {
        report.status = "partial".into();
    }
    report
}

/// Stat-only byte sum of a library package. Contents are never classified,
/// opened, or surfaced as media items.
fn measure_library(
    ctx: &ScanContext,
    path: &Path,
    kind: &'static str,
    label: &'static str,
) -> MediaLibraryRecord {
    let mut rec = MediaLibraryRecord {
        library_kind: kind.into(),
        label: label.into(),
        path: path.to_string_lossy().into_owned(),
        size_bytes: 0,
        file_count: 0,
        size_incomplete: false,
        permission_denied: false,
        class: MediaClass::Protected,
        reason: REASON_LIBRARY.into(),
    };

    if let Err(e) = std::fs::read_dir(path) {
        rec.size_incomplete = true;
        if is_permission(&e) {
            rec.permission_denied = true;
            ctx.note_permission_denied();
        } else {
            ctx.note_skipped_other();
        }
        return rec;
    }

    for entry in walkdir::WalkDir::new(path).follow_links(false) {
        if ctx.is_cancelled() {
            rec.size_incomplete = true;
            break;
        }
        match entry {
            Ok(e) if e.file_type().is_file() => match e.metadata() {
                Ok(md) => {
                    rec.size_bytes = rec.size_bytes.saturating_add(md.len());
                    rec.file_count += 1;
                }
                Err(_) => rec.size_incomplete = true,
            },
            Ok(_) => {}
            Err(e) => {
                rec.size_incomplete = true;
                if e.io_error().map(is_permission).unwrap_or(false) {
                    ctx.note_permission_denied();
                }
            }
        }
    }
    ctx.coverage.paths_inspected.fetch_add(1, Ordering::Relaxed);
    rec
}

// ─── Tests ────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::io::Write;

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("mc-media-{}-{}", tag, uuid::Uuid::new_v4()));
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn write(path: &Path, bytes: usize) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let mut f = fs::File::create(path).unwrap();
        f.write_all(&vec![7u8; bytes]).unwrap();
    }

    fn root(label: &str, path: &Path) -> MediaRoot {
        MediaRoot { label: label.into(), path: path.to_path_buf() }
    }

    #[test]
    fn photos_library_is_measured_but_never_traversed() {
        let d = tmp("lib");
        write(&d.join("loose.jpg"), 1_000);
        let lib = d.join("Photos Library.photoslibrary");
        write(&lib.join("originals/0/IMG_0001.heic"), 50_000);
        write(&lib.join("originals/1/IMG_0002.mov"), 70_000);
        write(&lib.join("database/Photos.sqlite"), 4_000);

        let ctx = ScanContext::for_tests();
        let r = build_with_roots(&ctx, &[root("Pictures", &d)]);

        assert_eq!(r.libraries.len(), 1);
        let l = &r.libraries[0];
        assert_eq!(l.library_kind, "photos");
        assert_eq!(l.size_bytes, 124_000, "library size is the stat-only byte sum");
        assert_eq!(l.file_count, 3);
        assert!(!l.size_incomplete && !l.permission_denied);
        assert_eq!(l.class, MediaClass::Protected);
        assert_eq!(r.totals.library_bytes, 124_000);

        // Nothing from inside the package leaks into media results.
        let all: Vec<&MediaFile> = r
            .largest_photos
            .iter()
            .chain(&r.largest_videos)
            .chain(&r.cloud_placeholders)
            .collect();
        assert!(all.iter().all(|f| !f.path.contains(".photoslibrary")));
        assert_eq!(r.totals.file_count, 1, "only the loose JPEG counts");
        assert_eq!(r.totals.size_bytes, 1_000);
        assert!(r.largest_videos.is_empty());

        fs::remove_dir_all(d).ok();
    }

    #[test]
    fn totals_sum_across_kinds_formats_roots_and_classes() {
        let a = tmp("sum-a");
        let b = tmp("sum-b");
        write(&a.join("x.JPG"), 100);
        write(&a.join("nested/y.heic"), 200);
        write(&a.join("raw/z.CR3"), 300);
        write(&b.join("clip.mov"), 400);
        write(&b.join("clip2.mkv"), 500);
        write(&b.join("song.mp3"), 60);
        write(&b.join("manual.pdf"), 70);
        write(&b.join("notes.txt"), 9_999); // not media — ignored

        let ctx = ScanContext::for_tests();
        let r = build_with_roots(&ctx, &[root("Pictures", &a), root("Downloads", &b)]);

        let kinds_count: u64 = r.by_kind.iter().map(|k| k.file_count).sum();
        let kinds_bytes: u64 = r.by_kind.iter().map(|k| k.size_bytes).sum();
        let fmt_count: u64 = r.by_format.iter().map(|f| f.file_count).sum();
        let fmt_bytes: u64 = r.by_format.iter().map(|f| f.size_bytes).sum();
        let root_bytes: u64 = r.roots.iter().map(|x| x.media_bytes).sum();

        assert_eq!(r.totals.file_count, 7);
        assert_eq!(r.totals.size_bytes, 1_630);
        assert_eq!(kinds_count, r.totals.file_count);
        assert_eq!(kinds_bytes, r.totals.size_bytes);
        assert_eq!(fmt_count, r.totals.file_count);
        assert_eq!(fmt_bytes, r.totals.size_bytes);
        assert_eq!(root_bytes, r.totals.size_bytes);
        assert_eq!(
            r.totals.protected_bytes + r.totals.review_bytes + r.totals.safe_bytes,
            r.totals.size_bytes
        );
        assert_eq!(r.by_kind.len(), 4, "all four kinds always present");
        assert!(r.by_format.iter().any(|f| f.format == "RAW" && f.kind == MediaKind::Photo));
        assert_eq!(r.largest_photos.len(), 3);
        assert_eq!(r.largest_videos[0].file_name, "clip2.mkv", "largest first");

        fs::remove_dir_all(a).ok();
        fs::remove_dir_all(b).ok();
    }

    #[test]
    fn cloud_placeholder_heuristic() {
        // Kernel says dataless → placeholder regardless of blocks.
        assert!(is_cloud_placeholder(5_000_000, 8, SF_DATALESS));
        // Non-zero size, zero blocks, not compressed → placeholder.
        assert!(is_cloud_placeholder(5_000_000, 0, 0));
        // Fully materialised file.
        assert!(!is_cloud_placeholder(5_000_000, 9_766, 0));
        // Empty file is not a placeholder.
        assert!(!is_cloud_placeholder(0, 0, 0));
        // decmpfs-compressed local file may show zero blocks — not a placeholder.
        assert!(!is_cloud_placeholder(4_000, 0, UF_COMPRESSED));
    }

    #[cfg(unix)]
    #[test]
    fn sparse_heic_is_flagged_as_cloud_placeholder() {
        let d = tmp("cloud");
        let ghost = d.join("IMG_9999.HEIC");
        let f = fs::File::create(&ghost).unwrap();
        f.set_len(3_000_000).unwrap(); // apparent size, zero allocated blocks
        drop(f);
        write(&d.join("local.heic"), 2_000);

        let ctx = ScanContext::for_tests();
        let r = build_with_roots(&ctx, &[root("Pictures", &d)]);

        assert_eq!(r.totals.cloud_placeholder_count, 1);
        assert_eq!(r.totals.cloud_placeholder_bytes, 3_000_000);
        assert_eq!(r.cloud_placeholders.len(), 1);
        let p = &r.cloud_placeholders[0];
        assert_eq!(p.file_name, "IMG_9999.HEIC");
        assert_eq!(p.format, "HEIC");
        assert_eq!(p.allocated_bytes, 0);
        assert!(r.largest_photos.iter().any(|f| f.file_name == "local.heic" && !f.cloud_placeholder));

        fs::remove_dir_all(d).ok();
    }

    #[test]
    fn every_media_item_is_protected_and_top_lists_capped() {
        let d = tmp("cap");
        for i in 0..30 {
            write(&d.join(format!("v{:02}.mp4", i)), 100 + i);
            write(&d.join(format!("p{:02}.png", i)), 100 + i);
        }
        let ctx = ScanContext::for_tests();
        let r = build_with_roots(&ctx, &[root("Movies", &d)]);

        assert_eq!(r.largest_videos.len(), TOP_N);
        assert_eq!(r.largest_photos.len(), TOP_N);
        assert_eq!(r.largest_videos[0].file_name, "v29.mp4");
        assert!(r.largest_videos.windows(2).all(|w| w[0].size_bytes >= w[1].size_bytes));
        assert!(r
            .largest_videos
            .iter()
            .chain(&r.largest_photos)
            .all(|f| f.class == MediaClass::Protected));
        assert_eq!(r.totals.file_count, 60, "cap applies to lists, not totals");

        fs::remove_dir_all(d).ok();
    }

    #[test]
    fn missing_root_is_reported_not_silently_empty() {
        let ghost = std::env::temp_dir().join(format!("mc-media-ghost-{}", uuid::Uuid::new_v4()));
        let ctx = ScanContext::for_tests();
        let r = build_with_roots(&ctx, &[root("Movies", &ghost)]);
        assert_eq!(r.roots.len(), 1);
        assert_eq!(r.roots[0].status, "missing");
        assert_eq!(r.totals.file_count, 0);
    }

    #[cfg(unix)]
    #[test]
    fn symlinks_not_followed_and_hard_links_counted_once() {
        let d = tmp("links");
        let outside = tmp("links-outside");
        write(&outside.join("secret.mov"), 9_000);
        std::os::unix::fs::symlink(&outside, d.join("linked-dir")).unwrap();
        std::os::unix::fs::symlink(outside.join("secret.mov"), d.join("alias.mov")).unwrap();
        write(&d.join("a.jpg"), 500);
        fs::hard_link(d.join("a.jpg"), d.join("a-hardlink.jpg")).unwrap();

        let ctx = ScanContext::for_tests();
        let r = build_with_roots(&ctx, &[root("Downloads", &d)]);

        assert_eq!(r.totals.file_count, 1, "hard link counted once, symlinks ignored");
        assert_eq!(r.totals.size_bytes, 500);
        assert!(r.largest_videos.is_empty());

        fs::remove_dir_all(d).ok();
        fs::remove_dir_all(outside).ok();
    }
}

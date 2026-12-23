// Phase 8b: Perceptual near-duplicate images.
//
// Finds visually similar photos (re-encodes, resizes, light edits, burst
// shots) using a 64-bit difference hash (dHash): decode → greyscale →
// area-average down to 9×8 → one bit per horizontal gradient. Two images
// are linked when their hashes differ in ≤ `threshold` bits and their
// aspect ratios agree within 10 %; groups are the connected components.
//
// Hard rules enforced:
//   - RECOMMENDATION ONLY. This report removes nothing. The review screen
//     builds its own list (`commands_v4::similar_set`), nothing in it is
//     preselected, and a look-alike must stay. Every group carries
//     `recommendation_only: true`; nothing produces a `ScanItem`. A near-
//     duplicate is never presented as an exact duplicate — exact copies
//     come only from `duplicates.rs` (SHA-256).
//   - READ-ONLY, LOCAL. Images are decoded in memory by pure-Rust decoders
//     (`image` crate: JPEG, PNG, GIF, TIFF, BMP). Nothing is written, no
//     thumbnails are cached, nothing leaves the machine.
//   - BOUNDED. Files over `max_file_bytes` are skipped; decoder limits cap
//     dimensions and allocation so a hostile file can't exhaust memory.
//   - NEVER FORCES A CLOUD DOWNLOAD — placeholders skipped before open().
//   - HEIC / HEIF / WebP / AVIF / RAW: decoded on macOS by the system ImageIO
//     framework (`platform::imageio`, Phase 8c) into a bounded thumbnail and
//     hashed by the same dHash code. Elsewhere there is no bundled decoder,
//     so they are counted as `unsupported_format`, never silently ignored.
//   - EXIF orientation is applied on both decode paths, so a rotated JPEG
//     export matches its HEIC original.
//   - HONEST. Corrupt
//     files are `decode_failed`. Blank / solid-colour images are
//     `skipped_low_detail` (their hash carries no signal and would chain
//     unrelated images together).
//   - Libraries, `.app`, `node_modules`, `.git`, `.Trash` never entered;
//     symlinks never followed; hard links counted once.

use crate::models::{
    DuplicateClass, DuplicateRootReport, MediaKind, NearDuplicateGroup, NearDuplicateImage,
    NearDuplicateReport, NearDuplicateStats,
};
use crate::platform;
use crate::scanners::photo_library::{classify_extension, file_stat, is_skipped_dir, library_kind};
use crate::scanners::ScanContext;
use rayon::prelude::*;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;

pub const DEFAULT_THRESHOLD: u32 = 8;
pub const DEFAULT_MIN_SIZE: u64 = 32 * 1024;
pub const DEFAULT_MAX_FILE: u64 = 100 * 1024 * 1024;
pub const MAX_GROUPS: usize = 500;
const SCANNER_NAME: &str = "Near-duplicate images";
/// Decoded everywhere by the pure-Rust `image` crate.
const DECODABLE: &[&str] = &["JPEG", "PNG", "GIF", "TIFF", "BMP"];
/// Decoded only via macOS ImageIO.
const NATIVE_ONLY: &[&str] = &["HEIC", "HEIF", "WebP", "AVIF", "RAW"];
/// Longest side of the ImageIO thumbnail fed to dHash.
#[cfg(target_os = "macos")]
const NATIVE_THUMB_PX: u32 = 512;

/// Can this build decode `format` at all?
pub fn can_decode(format: &str) -> bool {
    DECODABLE.contains(&format) || (cfg!(target_os = "macos") && NATIVE_ONLY.contains(&format))
}
const REASON: &str =
    "Similar-looking photo, not an exact copy. Recommendation only — compare in Finder / Explorer before removing anything.";

#[derive(Debug, Clone)]
pub struct NearRoot {
    pub label: String,
    pub path: PathBuf,
}

#[derive(Debug, Clone)]
pub struct NearOptions {
    pub threshold: u32,
    pub min_size: u64,
    pub max_file_bytes: u64,
    pub max_groups: usize,
}

impl Default for NearOptions {
    fn default() -> Self {
        Self {
            threshold: DEFAULT_THRESHOLD,
            min_size: DEFAULT_MIN_SIZE,
            max_file_bytes: DEFAULT_MAX_FILE,
            max_groups: MAX_GROUPS,
        }
    }
}

pub fn default_roots() -> Vec<NearRoot> {
    let home = platform::home();
    ["Pictures", "Downloads", "Desktop", "Documents"]
        .iter()
        .map(|d| NearRoot { label: (*d).into(), path: home.join(d) })
        .collect()
}

pub fn build(ctx: &ScanContext, threshold: Option<u32>) -> NearDuplicateReport {
    let opts = NearOptions {
        threshold: threshold.unwrap_or(DEFAULT_THRESHOLD).min(16),
        ..Default::default()
    };
    build_with(ctx, &default_roots(), &opts)
}

// ─── Hashing ──────────────────────────────────────────────────────

/// 64-bit dHash of an already-decoded image.
pub fn dhash(img: &image::DynamicImage) -> u64 {
    let small = img.thumbnail_exact(9, 8).to_luma8();
    let mut bits: u64 = 0;
    for y in 0..8 {
        for x in 0..8 {
            bits <<= 1;
            if small.get_pixel(x, y)[0] > small.get_pixel(x + 1, y)[0] {
                bits |= 1;
            }
        }
    }
    bits
}

/// Near-uniform images hash to (almost) all-zero or all-one bits.
fn is_low_detail(h: u64) -> bool {
    let ones = h.count_ones();
    ones <= 2 || ones >= 62
}

enum Decoded {
    Ok { w: u32, h: u32, hash: u64 },
    LowDetail,
    Failed,
}

fn finish(img: &image::DynamicImage, w: u32, h: u32) -> Decoded {
    let hash = dhash(img);
    if is_low_detail(hash) {
        return Decoded::LowDetail;
    }
    Decoded::Ok { w, h, hash }
}

/// Per-decode allocation cap for the pure-Rust decoders.
pub const MAX_DECODE_ALLOC: u64 = 192 * 1024 * 1024;
/// Most images decoded at the same time, whatever the core count, so peak
/// memory stays bounded (≈ DECODE_THREADS × MAX_DECODE_ALLOC worst case).
pub const DECODE_THREADS: usize = 4;

fn decode_and_hash(path: &Path, format: &str) -> Decoded {
    // Phase 14: a decoder bug on one crafted file must not take the app
    // down — treat a panic as "couldn't decode" and move on.
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        if NATIVE_ONLY.contains(&format) {
            return decode_native(path);
        }
        decode_rust(path)
    }))
    .unwrap_or(Decoded::Failed)
}

#[cfg(target_os = "macos")]
fn decode_native(path: &Path) -> Decoded {
    match platform::imageio::thumbnail(path, NATIVE_THUMB_PX) {
        Some(t) => finish(&image::DynamicImage::ImageRgb8(t.image), t.width, t.height),
        None => Decoded::Failed,
    }
}

#[cfg(not(target_os = "macos"))]
fn decode_native(_path: &Path) -> Decoded {
    Decoded::Failed // never reached: `can_decode` filters these out first
}

fn decode_rust(path: &Path) -> Decoded {
    match load_rust(path) {
        Some(img) => finish(&img, img.width(), img.height()),
        None => Decoded::Failed,
    }
}

/// A small JPEG for the review screen, made in memory and never stored.
pub fn preview_jpeg(path: &Path, max_px: u32) -> Option<Vec<u8>> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        #[cfg(target_os = "macos")]
        let img = platform::imageio::thumbnail(path, max_px as _).map(|t| image::DynamicImage::ImageRgb8(t.image)).or_else(|| load_rust(path))?;
        #[cfg(not(target_os = "macos"))]
        let img = load_rust(path)?;
        let small = if img.width().max(img.height()) > max_px { img.thumbnail(max_px, max_px) } else { img };
        let mut out = std::io::Cursor::new(Vec::new());
        small.to_rgb8().write_with_encoder(image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 80)).ok()?;
        Some(out.into_inner())
    }))
    .ok()
    .flatten()
}

fn load_rust(path: &Path) -> Option<image::DynamicImage> {
    use image::ImageDecoder;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(20_000);
    limits.max_image_height = Some(20_000);
    // Phase 14: 192 MB per decode (a 48 MP RGB8 photo is ~144 MB) and at
    // most DECODE_THREADS decodes at once — see `build_with`.
    limits.max_alloc = Some(MAX_DECODE_ALLOC);
    let mut reader = match image::ImageReader::open(path).and_then(|r| r.with_guessed_format()) {
        Ok(r) => r,
        Err(_) => return None,
    };
    reader.limits(limits);
    let mut decoder = match reader.into_decoder() {
        Ok(d) => d,
        Err(_) => return None,
    };
    let orientation = decoder.orientation().unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut img = match image::DynamicImage::from_decoder(decoder) {
        Ok(i) => i,
        Err(_) => return None,
    };
    img.apply_orientation(orientation);
    Some(img)
}

// ─── Collection ───────────────────────────────────────────────────

struct Candidate {
    path: PathBuf,
    root_label: String,
    size: u64,
    format: &'static str,
}

fn is_permission(e: &std::io::Error) -> bool {
    e.kind() == std::io::ErrorKind::PermissionDenied
}

fn collect(
    ctx: &ScanContext,
    root: &NearRoot,
    opts: &NearOptions,
    out: &mut Vec<Candidate>,
    seen_inodes: &mut HashSet<(u64, u64)>,
    seen_paths: &mut HashSet<PathBuf>,
    stats: &mut NearDuplicateStats,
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

        let Some(ext) = entry.path().extension().map(|e| e.to_string_lossy().to_ascii_lowercase())
        else {
            continue;
        };
        let Some((MediaKind::Photo, format)) = classify_extension(&ext) else { continue };
        let Ok(md) = entry.metadata() else {
            ctx.note_skipped_other();
            continue;
        };
        if md.len() < opts.min_size {
            continue;
        }
        if !seen_paths.insert(entry.path().to_path_buf()) {
            continue;
        }
        stats.images_found += 1;
        report.files_considered += 1;

        let st = file_stat(&md);
        if st.placeholder {
            stats.skipped_cloud_placeholders += 1;
            continue;
        }
        if let Some(key) = st.link_key {
            if !seen_inodes.insert(key) {
                stats.hard_links_collapsed += 1;
                continue;
            }
        }
        if !can_decode(format) {
            stats.unsupported_format += 1;
            continue;
        }
        if st.size > opts.max_file_bytes {
            stats.skipped_too_large += 1;
            continue;
        }
        out.push(Candidate {
            path: entry.path().to_path_buf(),
            root_label: root.label.clone(),
            size: st.size,
            format,
        });
    }
    if report.status == "scanned" && report.subpaths_skipped_permission > 0 {
        report.status = "partial".into();
    }
    report
}

// ─── Grouping ─────────────────────────────────────────────────────

struct Hashed {
    idx: usize,
    w: u32,
    h: u32,
    hash: u64,
}

fn find(parent: &mut [usize], mut x: usize) -> usize {
    while parent[x] != x {
        parent[x] = parent[parent[x]];
        x = parent[x];
    }
    x
}

fn aspect_close(a: &Hashed, b: &Hashed) -> bool {
    let ra = a.w as f64 / a.h.max(1) as f64;
    let rb = b.w as f64 / b.h.max(1) as f64;
    (ra - rb).abs() / ra.max(rb) <= 0.10
}

/// Do these two directly look alike? The same test that links a group.
pub fn alike(a: &NearDuplicateImage, b: &NearDuplicateImage, threshold: u32) -> bool {
    let h = |i: &NearDuplicateImage| u64::from_str_radix(&i.dhash, 16).ok();
    let ratio = |i: &NearDuplicateImage| i.width as f64 / i.height.max(1) as f64;
    let (ra, rb) = (ratio(a), ratio(b));
    h(a).zip(h(b)).map_or(false, |(x, y)| (x ^ y).count_ones() <= threshold) && (ra - rb).abs() / ra.max(rb) <= 0.10
}

pub fn build_with(ctx: &ScanContext, roots: &[NearRoot], opts: &NearOptions) -> NearDuplicateReport {
    let mut stats = NearDuplicateStats::default();
    let mut cands = Vec::new();
    let mut seen_inodes = HashSet::new();
    let mut seen_paths = HashSet::new();
    let root_reports: Vec<DuplicateRootReport> = roots
        .iter()
        .map(|r| collect(ctx, r, opts, &mut cands, &mut seen_inodes, &mut seen_paths, &mut stats))
        .collect();
    ctx.emit_progress(SCANNER_NAME, 0, false);

    // Decode + hash in parallel, on a small dedicated pool so memory stays
    // bounded on many-core machines.
    let threads = DECODE_THREADS.min(std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1));
    let work = || -> Vec<(usize, Decoded)> {
        cands
            .par_iter()
            .enumerate()
            .map(|(i, c)| {
                if ctx.is_cancelled() {
                    return (i, Decoded::Failed);
                }
                (i, decode_and_hash(&c.path, c.format))
            })
            .collect()
    };
    let results = match rayon::ThreadPoolBuilder::new().num_threads(threads).build() {
        Ok(pool) => pool.install(work),
        Err(_) => work(),
    };

    let mut hashed: Vec<Hashed> = Vec::new();
    for (idx, d) in results {
        match d {
            Decoded::Ok { w, h, hash } => hashed.push(Hashed { idx, w, h, hash }),
            Decoded::LowDetail => stats.skipped_low_detail += 1,
            Decoded::Failed => {
                if !ctx.is_cancelled() {
                    stats.decode_failed += 1;
                }
            }
        }
    }
    stats.decoded = hashed.len() as u64 + stats.skipped_low_detail;
    ctx.coverage.paths_inspected.fetch_add(stats.decoded as usize, Ordering::Relaxed);
    ctx.emit_progress(SCANNER_NAME, hashed.len(), false);

    // Pairwise linking (popcount is ~1 ns; 20k images ≈ 0.2 s).
    let n = hashed.len();
    let mut parent: Vec<usize> = (0..n).collect();
    for i in 0..n {
        if i % 1024 == 0 && ctx.is_cancelled() {
            break;
        }
        for j in (i + 1)..n {
            if (hashed[i].hash ^ hashed[j].hash).count_ones() <= opts.threshold
                && aspect_close(&hashed[i], &hashed[j])
            {
                let (a, b) = (find(&mut parent, i), find(&mut parent, j));
                if a != b {
                    parent[a] = b;
                }
            }
        }
    }
    let mut comps: HashMap<usize, Vec<usize>> = HashMap::new();
    for i in 0..n {
        let r = find(&mut parent, i);
        comps.entry(r).or_default().push(i);
    }

    let mut groups: Vec<NearDuplicateGroup> = Vec::new();
    for (_, mut members) in comps.into_iter().filter(|(_, v)| v.len() >= 2) {
        members.sort_by(|a, b| cands[hashed[*a].idx].path.cmp(&cands[hashed[*b].idx].path));
        let keep_pos = members
            .iter()
            .enumerate()
            .max_by(|(_, a), (_, b)| {
                let (ha, hb) = (&hashed[**a], &hashed[**b]);
                let (ca, cb) = (&cands[ha.idx], &cands[hb.idx]);
                (ha.w as u64 * ha.h as u64)
                    .cmp(&(hb.w as u64 * hb.h as u64))
                    .then(ca.size.cmp(&cb.size))
                    .then(cb.path.cmp(&ca.path))
            })
            .map(|(p, _)| p)
            .unwrap_or(0);
        let keep_hash = hashed[members[keep_pos]].hash;
        let mut max_distance = 0;
        for (a, &i) in members.iter().enumerate() {
            for &j in &members[a + 1..] {
                max_distance = max_distance.max((hashed[i].hash ^ hashed[j].hash).count_ones());
            }
        }
        let files: Vec<NearDuplicateImage> = members
            .iter()
            .map(|&m| {
                let h = &hashed[m];
                let c = &cands[h.idx];
                NearDuplicateImage {
                    path: c.path.to_string_lossy().into_owned(),
                    root_label: c.root_label.clone(),
                    size_bytes: c.size,
                    width: h.w,
                    height: h.h,
                    format: c.format.into(),
                    dhash: format!("{:016x}", h.hash),
                    distance_to_keep: (h.hash ^ keep_hash).count_ones(),
                    class: DuplicateClass::Protected,
                    reason: REASON.into(),
                }
            })
            .collect();
        let potential_bytes =
            files.iter().enumerate().filter(|(i, _)| *i != keep_pos).map(|(_, f)| f.size_bytes).sum();
        groups.push(NearDuplicateGroup {
            files,
            max_distance,
            suggested_keep: keep_pos,
            suggestion_reason:
                "Suggestion only: highest-resolution version. Compare before removing anything.".into(),
            recommendation_only: true,
            potential_bytes,
        });
    }

    groups.sort_by(|a, b| {
        b.potential_bytes.cmp(&a.potential_bytes).then_with(|| a.files[0].path.cmp(&b.files[0].path))
    });
    stats.groups = groups.len() as u64;
    stats.images_in_groups = groups.iter().map(|g| g.files.len() as u64).sum();
    stats.potential_bytes = groups.iter().map(|g| g.potential_bytes).sum();
    let groups_truncated = groups.len() > opts.max_groups;
    groups.truncate(opts.max_groups);
    ctx.emit_progress(SCANNER_NAME, groups.len(), true);

    NearDuplicateReport {
        generated_at: chrono::Utc::now(),
        platform: std::env::consts::OS.into(),
        threshold: opts.threshold,
        roots: root_reports,
        groups,
        groups_truncated,
        stats,
        coverage: ctx.coverage_snapshot(vec!["near-duplicates".into()], ctx.is_cancelled()),
    }
}

// ─── Tests ────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use image::{DynamicImage, ImageBuffer, Rgb};
    use std::fs;

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("mc-near-{}-{}", tag, uuid::Uuid::new_v4()));
        fs::create_dir_all(&d).unwrap();
        d
    }

    /// A "photo" with real structure: diagonal gradient + a bright blob.
    fn scene(w: u32, h: u32, seed: u32) -> DynamicImage {
        DynamicImage::ImageRgb8(ImageBuffer::from_fn(w, h, |x, y| {
            let fx = x as f32 / w as f32;
            let fy = y as f32 / h as f32;
            let base = ((fx * 0.6 + fy * 0.4) * 200.0) as u8;
            let blob = {
                let (cx, cy) = (0.3 + 0.1 * seed as f32, 0.6);
                let d = ((fx - cx).powi(2) + (fy - cy).powi(2)).sqrt();
                if d < 0.15 { 55 } else { 0 }
            };
            let stripes = if ((fx * 7.0) as u32 + seed) % 2 == 0 { 20 } else { 0 };
            let v = base.saturating_add(blob).saturating_add(stripes);
            Rgb([v, v.saturating_sub(30), 255 - v])
        }))
    }

    /// An unrelated image: vertical bands + checkerboard.
    fn other(w: u32, h: u32) -> DynamicImage {
        DynamicImage::ImageRgb8(ImageBuffer::from_fn(w, h, |x, y| {
            let v = if ((x / 37) + (y / 23)) % 2 == 0 { 230 } else { 15 };
            let band = ((w - x) * 255 / w) as u8;
            Rgb([v, band, v / 2])
        }))
    }

    fn save_jpeg(img: &DynamicImage, path: &Path, quality: u8) {
        let mut f = fs::File::create(path).unwrap();
        let enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut f, quality);
        img.to_rgb8().write_with_encoder(enc).unwrap();
    }

    fn opts() -> NearOptions {
        NearOptions { min_size: 1, ..Default::default() }
    }

    fn run(d: &Path, o: &NearOptions) -> NearDuplicateReport {
        build_with(
            &ScanContext::for_tests(),
            &[NearRoot { label: "Pictures".into(), path: d.to_path_buf() }],
            o,
        )
    }

    #[test]
    fn reencoded_and_resized_copies_are_grouped() {
        let d = tmp("group");
        let s = scene(1200, 800, 0);
        s.save(d.join("original.png")).unwrap();
        save_jpeg(&s, &d.join("export.jpg"), 60);
        save_jpeg(&s.resize_exact(600, 400, image::imageops::FilterType::Triangle), &d.join("small.jpg"), 80);
        other(1200, 800).save(d.join("unrelated.png")).unwrap();

        let r = run(&d, &opts());
        assert_eq!(r.stats.decoded, 4);
        assert_eq!(r.groups.len(), 1, "{:#?}", r.groups);
        let g = &r.groups[0];
        assert_eq!(g.files.len(), 3);
        assert!(g.files.iter().all(|f| !f.path.contains("unrelated")));
        assert!(g.recommendation_only);
        assert!(g.files.iter().all(|f| f.class == DuplicateClass::Protected));
        let keep = &g.files[g.suggested_keep];
        assert_eq!((keep.width, keep.height), (1200, 800), "keep = highest resolution");
        assert_eq!(keep.distance_to_keep, 0);
        assert!(g.max_distance <= r.threshold * 2);
        fs::remove_dir_all(d).ok();
    }

    #[test]
    fn near_duplicate_never_flagged_as_exact() {
        let d = tmp("notexact");
        let s = scene(800, 600, 1);
        save_jpeg(&s, &d.join("a.jpg"), 90);
        save_jpeg(&s, &d.join("b.jpg"), 50); // same picture, different bytes, same type
        let near = run(&d, &opts());
        assert_eq!(near.groups.len(), 1, "perceptually the same");

        let exact = crate::scanners::duplicates::build_with(
            &ScanContext::for_tests(),
            &[crate::scanners::duplicates::DupRoot { label: "Pictures".into(), path: d.clone() }],
            &crate::scanners::duplicates::DupOptions { min_size: 1, verify_bytes: true, max_groups: 10 },
        );
        assert!(exact.groups.is_empty(), "exact engine must not claim these are duplicates");
        fs::remove_dir_all(d).ok();
    }

    #[test]
    fn different_images_not_grouped() {
        let d = tmp("diff");
        scene(800, 600, 0).save(d.join("one.png")).unwrap();
        other(800, 600).save(d.join("two.png")).unwrap();
        scene(800, 600, 3).rotate90().save(d.join("three.png")).unwrap();
        let r = run(&d, &opts());
        assert_eq!(r.stats.decoded, 3);
        assert!(r.groups.is_empty(), "{:#?}", r.groups);
        fs::remove_dir_all(d).ok();
    }

    #[test]
    fn unsupported_corrupt_and_blank_images_are_counted_not_hidden() {
        let d = tmp("honest");
        fs::write(d.join("IMG_0001.HEIC"), vec![1u8; 5000]).unwrap();
        fs::write(d.join("photo.webp"), vec![1u8; 5000]).unwrap();
        fs::write(d.join("broken.jpg"), b"definitely not a jpeg").unwrap();
        let blank = DynamicImage::ImageRgb8(ImageBuffer::from_pixel(400, 300, Rgb([128, 128, 128])));
        blank.save(d.join("blank1.png")).unwrap();
        blank.save(d.join("blank2.png")).unwrap();
        fs::write(d.join("notes.txt"), b"ignored").unwrap();

        let r = run(&d, &opts());
        assert_eq!(r.stats.images_found, 5);
        if cfg!(target_os = "macos") {
            // ImageIO attempts HEIC/WebP; random bytes fail to decode.
            assert_eq!(r.stats.unsupported_format, 0);
            assert_eq!(r.stats.decode_failed, 3);
        } else {
            assert_eq!(r.stats.unsupported_format, 2);
            assert_eq!(r.stats.decode_failed, 1);
        }
        assert_eq!(r.stats.skipped_low_detail, 2);
        assert!(r.groups.is_empty(), "blank images must not form a group");
        fs::remove_dir_all(d).ok();
    }

    #[cfg(unix)]
    #[test]
    fn placeholders_hard_links_and_libraries_skipped() {
        let d = tmp("skips");
        let s = scene(640, 480, 2);
        s.save(d.join("a.png")).unwrap();
        fs::hard_link(d.join("a.png"), d.join("a-link.png")).unwrap();
        let ghost = fs::File::create(d.join("cloud.jpg")).unwrap();
        ghost.set_len(400_000).unwrap();
        drop(ghost);
        let lib = d.join("Photos Library.photoslibrary/originals");
        fs::create_dir_all(&lib).unwrap();
        s.save(lib.join("a.png")).unwrap();

        let r = run(&d, &opts());
        assert_eq!(r.stats.hard_links_collapsed, 1);
        assert_eq!(r.stats.skipped_cloud_placeholders, 1);
        assert_eq!(r.stats.decoded, 1, "library copy never entered");
        assert!(r.groups.is_empty());
        fs::remove_dir_all(d).ok();
    }

    #[test]
    fn dhash_is_stable_and_size_invariant() {
        let s = scene(1000, 750, 0);
        let a = dhash(&s);
        let b = dhash(&s.resize_exact(250, 188, image::imageops::FilterType::Triangle));
        assert!((a ^ b).count_ones() <= 4, "resize changes ≤ 4 bits, got {}", (a ^ b).count_ones());
        assert_eq!(a, dhash(&s));
        assert!(!is_low_detail(a));
        assert!(is_low_detail(0) && is_low_detail(u64::MAX));
    }

    /// macOS only: `sips` (ships with every Mac) converts a PNG to HEIC; the
    /// HEIC must decode through ImageIO and group with its PNG source.
    #[cfg(target_os = "macos")]
    #[test]
    fn heic_decoded_via_imageio_and_grouped_with_png_source() {
        let d = tmp("heic");
        let s = scene(1600, 1200, 0);
        s.save(d.join("source.png")).unwrap();
        other(1600, 1200).save(d.join("unrelated.png")).unwrap();
        let out = std::process::Command::new("/usr/bin/sips")
            .args(["-s", "format", "heic"])
            .arg(d.join("source.png"))
            .arg("--out")
            .arg(d.join("IMG_0001.HEIC"))
            .output()
            .expect("sips must exist on macOS");
        assert!(out.status.success(), "sips HEIC export failed: {}", String::from_utf8_lossy(&out.stderr));

        let t = crate::platform::imageio::thumbnail(&d.join("IMG_0001.HEIC"), NATIVE_THUMB_PX)
            .expect("ImageIO must decode HEIC");
        assert_eq!((t.width, t.height), (1600, 1200), "original dims, not thumbnail dims");
        assert!(t.image.width() <= NATIVE_THUMB_PX && t.image.height() <= NATIVE_THUMB_PX);

        let r = run(&d, &opts());
        assert_eq!(r.stats.unsupported_format, 0);
        assert_eq!(r.stats.decode_failed, 0);
        assert_eq!(r.groups.len(), 1, "{:#?}", r.groups);
        let g = &r.groups[0];
        assert_eq!(g.files.len(), 2);
        assert!(g.files.iter().any(|f| f.format == "HEIC"));
        assert!(g.files.iter().all(|f| !f.path.contains("unrelated")));
        fs::remove_dir_all(d).ok();
    }

    #[test]
    fn can_decode_matches_platform() {
        for f in ["JPEG", "PNG", "GIF", "TIFF", "BMP"] {
            assert!(can_decode(f));
        }
        for f in ["HEIC", "HEIF", "WebP", "AVIF", "RAW"] {
            assert_eq!(can_decode(f), cfg!(target_os = "macos"), "{}", f);
        }
        assert!(!can_decode("MP4"));
    }
}

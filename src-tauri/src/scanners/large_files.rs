use crate::models::{Category, LargeFilePreset, RiskLevel, ScanError, ScanItem, ScanMode};
use crate::scanners::photo_library::{file_stat, library_kind};
use std::collections::HashMap;
use crate::scanners::{ScanContext, ScanOutcome, Scanner};
use std::path::PathBuf;

/// Files (and packages) at or above `ctx.large_file_threshold`.
///
/// Phase 9 revamp:
///   - Threshold is user-configurable (presets 100 MB … 10 GB, or custom
///     10 MB ..= 1 TB) via `ScanRequest.large_file_threshold`.
///   - Recursive walk (was: top level only), never crossing a mount
///     boundary, never following symlinks, cancellable per entry.
///   - Roots depend on the scan mode:
///       Deep          → Downloads, Movies (Videos), Desktop
///       FullSystem    → the whole home folder (minus ~/.Trash)
///       CustomFolder  → `ctx.custom_root`
///       ExternalDrive → `ctx.custom_root`
///   - Packages (.app bundles, Photos / iMovie / Final Cut libraries, …)
///     are reported as one item, measured whole — never as their insides.
///
/// Classification: EVERY item is Protected in every mode (informational —
/// open Finder / Explorer to act). Large files on external drives stay
/// Protected too until Phase 10 adds mount-boundary + mtime re-checks to
/// the deletion engine; only then is a Review tier for them safe.
pub struct LargeFilesScanner;

pub const DEFAULT_THRESHOLD: u64 = 500 * 1024 * 1024;
pub const MIN_THRESHOLD: u64 = 10 * 1024 * 1024;
pub const MAX_THRESHOLD: u64 = 1024 * 1024 * 1024 * 1024;
const MAX_ITEMS: usize = 100;
const NAME: &str = "Large files";

pub fn presets() -> Vec<LargeFilePreset> {
    const MB: u64 = 1024 * 1024;
    const GB: u64 = 1024 * MB;
    [("100 MB", 100 * MB), ("250 MB", 250 * MB), ("500 MB", 500 * MB), ("1 GB", GB), ("5 GB", 5 * GB), ("10 GB", 10 * GB)]
        .into_iter()
        .map(|(l, b)| LargeFilePreset { label: l.into(), bytes: b })
        .collect()
}

/// Accept a user-supplied threshold or explain why not.
pub fn validate_threshold(bytes: Option<u64>) -> Result<u64, String> {
    match bytes {
        None => Ok(DEFAULT_THRESHOLD),
        Some(b) if (MIN_THRESHOLD..=MAX_THRESHOLD).contains(&b) => Ok(b),
        Some(b) => Err(format!(
            "Large-file threshold must be between 10 MB and 1 TB (got {} bytes).",
            b
        )),
    }
}

struct Root {
    path: PathBuf,
    label: String,
}

fn roots_for(ctx: &ScanContext) -> Vec<Root> {
    let home = crate::platform::home();
    let named = |d: &str| Root { path: home.join(d), label: d.into() };
    match ctx.mode {
        ScanMode::Quick => vec![],
        ScanMode::Deep => {
            #[cfg(target_os = "macos")]
            let video = "Movies";
            #[cfg(not(target_os = "macos"))]
            let video = "Videos";
            vec![named("Downloads"), named(video), named("Desktop")]
        }
        ScanMode::FullSystem => vec![Root { path: home, label: "Home".into() }],
        ScanMode::CustomFolder | ScanMode::ExternalDrive => ctx
            .custom_root
            .iter()
            .map(|p| Root {
                path: p.clone(),
                label: p
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| p.to_string_lossy().into_owned()),
            })
            .collect(),
    }
}

fn is_package_dir(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    library_kind(name).is_some()
        || [".app", ".xcarchive", ".pkg", ".bundle"].iter().any(|s| n.ends_with(s))
}

impl Scanner for LargeFilesScanner {
    fn name(&self) -> &'static str { NAME }

    fn runs_in(&self, mode: ScanMode) -> bool {
        matches!(
            mode,
            ScanMode::Deep | ScanMode::FullSystem | ScanMode::CustomFolder | ScanMode::ExternalDrive
        )
    }

    fn scan(&self, ctx: &ScanContext) -> ScanOutcome {
        let mut items: Vec<ScanItem> = Vec::new();
        let mut errors = Vec::new();
        let threshold = ctx.large_file_threshold.max(1);
        // Hard links: one item per inode; extra names noted on that item.
        let mut by_inode: HashMap<(u64, u64), (usize, u32)> = HashMap::new();

        for root in roots_for(ctx) {
            if ctx.is_cancelled() {
                break;
            }
            if let Err(e) = std::fs::read_dir(&root.path) {
                let user_chosen =
                    matches!(ctx.mode, ScanMode::CustomFolder | ScanMode::ExternalDrive);
                if e.kind() == std::io::ErrorKind::NotFound && !user_chosen {
                    continue; // e.g. no ~/Movies on this machine
                }
                if e.kind() == std::io::ErrorKind::PermissionDenied {
                    ctx.note_permission_denied();
                }
                errors.push(ScanError {
                    scanner: NAME.into(),
                    path: root.path.to_string_lossy().into_owned(),
                    reason: format!("{}", e),
                });
                continue;
            }

            let mut denied = 0u64;
            let mut it = walkdir::WalkDir::new(&root.path)
                .follow_links(false)
                .same_file_system(true)
                .into_iter();
            loop {
                if ctx.is_cancelled() {
                    break;
                }
                let entry = match it.next() {
                    None => break,
                    Some(Ok(e)) => e,
                    Some(Err(e)) => {
                        if e.io_error().map(|io| io.kind() == std::io::ErrorKind::PermissionDenied).unwrap_or(false) {
                            denied += 1;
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
                let name = entry.file_name().to_string_lossy().into_owned();
                let (size, kind) = if ft.is_dir() {
                    if entry.depth() == 0 {
                        continue;
                    }
                    if name == ".Trash" || name == ".Trashes" {
                        it.skip_current_dir();
                        continue;
                    }
                    if !is_package_dir(&name) {
                        continue;
                    }
                    it.skip_current_dir();
                    match ctx.measured_size(entry.path()) {
                        Ok(s) => (s, "package"),
                        Err(_) => continue,
                    }
                } else if ft.is_file() {
                    ctx.note_discovered(1);
                    let md = match entry.metadata() {
                        Ok(md) => md,
                        Err(_) => continue,
                    };
                    if md.len() < threshold {
                        continue;
                    }
                    if let Some(key) = file_stat(&md).link_key {
                        if let Some((idx, extra)) = by_inode.get_mut(&key) {
                            *extra += 1;
                            let base = items[*idx].display_name.split(" (+").next().unwrap_or("").to_string();
                            items[*idx].display_name = format!("{} (+{} hard link{})", base, extra, if *extra == 1 { "" } else { "s" });
                            continue;
                        }
                        by_inode.insert(key, (items.len(), 0));
                    }
                    (md.len(), "file")
                } else {
                    continue;
                };
                if size < threshold {
                    continue;
                }
                let display = if kind == "package" {
                    format!("Large package in {}: {}", root.label, name)
                } else {
                    format!("Large file in {}: {}", root.label, name)
                };
                items.push(ScanItem::new(
                    entry.path().to_string_lossy().into_owned(),
                    size,
                    display,
                    Category::LargeFile,
                    RiskLevel::Protected,
                    "Large personal file — this app will not touch personal files, but wanted you to see it.",
                    "Mac Cleaner won't delete personal files. Open Finder / Explorer to move or delete.",
                    None,
                ));
            }
            if denied > 0 {
                errors.push(ScanError {
                    scanner: NAME.into(),
                    path: root.path.to_string_lossy().into_owned(),
                    reason: format!("{} sub-folder(s) could not be read (permission denied).", denied),
                });
            }
        }

        // Largest first; cap so the UI isn't flooded.
        items.sort_by(|a, b| b.size.cmp(&a.size).then_with(|| a.path.cmp(&b.path)));
        items.truncate(MAX_ITEMS);
        ScanOutcome { items, errors }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("mc-large-{}-{}", tag, uuid::Uuid::new_v4()));
        fs::create_dir_all(&d).unwrap();
        d
    }

    /// Sparse file: large apparent size, no disk cost.
    fn sparse(p: &std::path::Path, len: u64) {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::File::create(p).unwrap().set_len(len).unwrap();
    }

    fn ctx_for(mode: ScanMode, root: &std::path::Path, threshold: u64) -> ScanContext {
        ScanContext::new("t".into(), mode, Some(root.to_path_buf()), Arc::new(AtomicBool::new(false)), None)
            .with_large_file_threshold(threshold)
    }

    const MB: u64 = 1024 * 1024;

    #[test]
    fn custom_root_recursive_threshold_and_all_protected() {
        let d = tmp("custom");
        sparse(&d.join("a/b/c/deep-video.mkv"), 300 * MB);
        sparse(&d.join("vm.img"), 2048 * MB);
        sparse(&d.join("small.zip"), 50 * MB);
        fs::create_dir_all(d.join("Big.app/Contents")).unwrap();
        fs::write(d.join("Big.app/Contents/x"), b"tiny").unwrap();

        let r = LargeFilesScanner.scan(&ctx_for(ScanMode::CustomFolder, &d, 100 * MB));
        let names: Vec<&str> = r.items.iter().map(|i| i.display_name.as_str()).collect();
        assert_eq!(r.items.len(), 2, "{:?}", names);
        assert!(r.items[0].path.ends_with("vm.img"), "largest first");
        assert!(r.items[1].path.ends_with("deep-video.mkv"), "found 3 levels deep");
        assert!(r.items.iter().all(|i| i.risk == RiskLevel::Protected));

        // Raising the threshold drops the smaller one.
        let r = LargeFilesScanner.scan(&ctx_for(ScanMode::CustomFolder, &d, 1024 * MB));
        assert_eq!(r.items.len(), 1);
        fs::remove_dir_all(d).ok();
    }

    #[test]
    fn packages_reported_whole_not_their_insides() {
        let d = tmp("pkg");
        sparse(&d.join("Huge.app/Contents/Resources/blob.dat"), 400 * MB);
        let r = LargeFilesScanner.scan(&ctx_for(ScanMode::ExternalDrive, &d, 100 * MB));
        assert_eq!(r.items.len(), 1);
        assert!(r.items[0].path.ends_with("Huge.app"));
        assert!(r.items[0].display_name.starts_with("Large package"));
        assert_eq!(r.items[0].risk, RiskLevel::Protected, "external drive is still Protected");
        fs::remove_dir_all(d).ok();
    }

    #[cfg(unix)]
    #[test]
    fn hard_links_reported_once() {
        let d = tmp("hardlink");
        sparse(&d.join("build/app.bin"), 300 * MB);
        fs::create_dir_all(d.join("build/deps")).unwrap();
        fs::hard_link(d.join("build/app.bin"), d.join("build/deps/app.bin")).unwrap();
        let r = LargeFilesScanner.scan(&ctx_for(ScanMode::CustomFolder, &d, 100 * MB));
        assert_eq!(r.items.len(), 1, "one inode → one item");
        assert!(r.items[0].display_name.ends_with("(+1 hard link)"), "{}", r.items[0].display_name);
        fs::remove_dir_all(d).ok();
    }

    #[test]
    fn cancellation_stops_the_walk() {
        let d = tmp("cancel");
        sparse(&d.join("x.bin"), 200 * MB);
        let ctx = ctx_for(ScanMode::CustomFolder, &d, 100 * MB);
        ctx.cancel.store(true, Ordering::Relaxed);
        assert!(LargeFilesScanner.scan(&ctx).items.is_empty());
        fs::remove_dir_all(d).ok();
    }

    #[test]
    fn missing_custom_root_is_an_error_not_silence() {
        let d = tmp("gone");
        fs::remove_dir_all(&d).unwrap();
        // e.g. the external drive was unplugged between validation and scan.
        let r = LargeFilesScanner.scan(&ctx_for(ScanMode::ExternalDrive, &d, 100 * MB));
        assert!(r.items.is_empty());
        assert_eq!(r.errors.len(), 1, "a vanished user-chosen root must be reported");
    }

    #[test]
    fn threshold_validation_and_presets() {
        assert_eq!(validate_threshold(None).unwrap(), DEFAULT_THRESHOLD);
        assert_eq!(validate_threshold(Some(100 * MB)).unwrap(), 100 * MB);
        assert!(validate_threshold(Some(MB)).is_err(), "1 MB would flood the list");
        assert!(validate_threshold(Some(MAX_THRESHOLD + 1)).is_err());
        let p = presets();
        let labels: Vec<&str> = p.iter().map(|x| x.label.as_str()).collect();
        assert_eq!(labels, ["100 MB", "250 MB", "500 MB", "1 GB", "5 GB", "10 GB"]);
        assert!(p.iter().all(|x| validate_threshold(Some(x.bytes)).is_ok()));
        assert!(p.windows(2).all(|w| w[0].bytes < w[1].bytes));
    }

    #[test]
    fn quick_mode_has_no_roots() {
        let ctx = ScanContext::new("t".into(), ScanMode::Quick, None, Arc::new(AtomicBool::new(false)), None);
        assert!(roots_for(&ctx).is_empty());
    }
}

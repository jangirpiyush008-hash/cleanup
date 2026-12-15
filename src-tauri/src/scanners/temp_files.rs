use crate::models::{Category, RiskLevel, ScanError, ScanItem};
use crate::scanners::{ScanContext, ScanOutcome, Scanner};

/// System temp directories the current user owns. Never /tmp entries the
/// user doesn't own (checked at delete time by ProtectedPaths).
pub struct TempFilesScanner;

/// Entries younger than this may belong to something running right now.
const MIN_AGE: std::time::Duration = std::time::Duration::from_secs(7 * 24 * 3600);
/// Smaller entries aren't worth a row.
const MIN_ENTRY: u64 = 1024 * 1024;
const MAX_ITEMS_PER_DIR: usize = 200;

impl Scanner for TempFilesScanner {
    fn name(&self) -> &'static str { "Temporary files" }
    fn runs_in(&self, mode: crate::models::ScanMode) -> bool {
        matches!(mode, crate::models::ScanMode::Quick | crate::models::ScanMode::Deep | crate::models::ScanMode::FullSystem)
    }

    fn scan(&self, ctx: &ScanContext) -> ScanOutcome {
        let mut items = Vec::new();
        let mut errors = Vec::new();

        // Per-user temp candidates. macOS gives each user a private tmp
        // via TMPDIR — safe to enumerate. Windows uses %TEMP% inside the
        // user's AppData.
        let candidates = user_temp_dirs();

        for dir in candidates {
            if !dir.exists() { continue; }
            let entries = match std::fs::read_dir(&dir) {
                Ok(e) => e,
                Err(e) => {
                    errors.push(ScanError {
                        scanner: "Temporary files".into(),
                        path: dir.to_string_lossy().into_owned(),
                        reason: format!("{}", e),
                    });
                    continue;
                }
            };
            // Phase 14: offer the entries inside, never the temp folder
            // itself (apps hold it open; on Linux it is /tmp for everyone).
            // Only entries untouched for MIN_AGE and at least MIN_ENTRY
            // bytes, largest first, capped.
            let now = std::time::SystemTime::now();
            let mut found: Vec<(std::path::PathBuf, u64)> = Vec::new();
            for entry in entries.filter_map(Result::ok) {
                if ctx.is_cancelled() { break; }
                let path = entry.path();
                let Ok(md) = std::fs::symlink_metadata(&path) else { continue };
                if md.file_type().is_symlink() { continue; }
                let old_enough = md
                    .modified()
                    .ok()
                    .and_then(|m| now.duration_since(m).ok())
                    .map_or(false, |age| age >= MIN_AGE);
                if !old_enough { continue; }
                let size = if md.is_file() { md.len() } else { ctx.measured_size(&path).unwrap_or(0) };
                if size >= MIN_ENTRY {
                    found.push((path, size));
                }
            }
            found.sort_by(|a, b| b.1.cmp(&a.1));
            found.truncate(MAX_ITEMS_PER_DIR);
            for (path, size) in found {
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                items.push(ScanItem::new(
                    path.to_string_lossy().into_owned(),
                    size,
                    format!("Temporary: {}", name),
                    Category::Temp,
                    RiskLevel::SafeToClean,
                    "Leftover temporary data, untouched for over a week.",
                    "Moved to Trash. Nothing depends on old temp files persisting.",
                    None,
                ));
            }
        }
        ScanOutcome { items, errors }
    }
}

fn user_temp_dirs() -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    // std::env::temp_dir is per-user on macOS ($TMPDIR under
    // /var/folders/...) and per-user on Windows (%TEMP% in AppData\Local).
    out.push(std::env::temp_dir());

    #[cfg(target_os = "windows")]
    {
        if let Some(local) = dirs::cache_dir() {
            // %LOCALAPPDATA%\Temp — same as above on Windows usually,
            // but include just in case.
            out.push(local.join("Temp"));
        }
    }
    out.sort(); out.dedup();
    out
}

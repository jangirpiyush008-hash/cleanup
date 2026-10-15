use crate::models::{Category, RiskLevel, ScanError, ScanItem};
use crate::platform;
use crate::safety::deletion::measure_size;
use crate::scanners::{ScanOutcome, Scanner};

/// Python `uv` cache. uv re-downloads/re-builds on demand.
/// On macOS the default is `~/.cache/uv/`. uv respects `UV_CACHE_DIR`
/// (we honor it if set and resolves under the user's home).
pub struct UvCacheScanner;

impl Scanner for UvCacheScanner {
    fn name(&self) -> &'static str { "uv cache" }

    fn scan(&self) -> ScanOutcome {
        let home = platform::home();

        // Primary candidate: UV_CACHE_DIR env, if set and under HOME.
        let mut candidates: Vec<std::path::PathBuf> = Vec::new();
        if let Ok(custom) = std::env::var("UV_CACHE_DIR") {
            let p = std::path::PathBuf::from(custom);
            if p.starts_with(&home) {
                candidates.push(p);
            }
        }
        // Defaults
        candidates.push(home.join(".cache").join("uv"));
        candidates.push(home.join("Library").join("Caches").join("uv"));

        let mut items = Vec::new();
        let mut errors = Vec::new();

        for candidate in candidates {
            if !candidate.exists() { continue; }
            match measure_size(&candidate) {
                Ok(size) if size >= 10 * 1024 * 1024 => {
                    items.push(ScanItem::new(
                        candidate.to_string_lossy().into_owned(),
                        size,
                        "uv cache",
                        Category::PackageManager,
                        RiskLevel::SafeToClean,
                        "Python uv's download / wheel cache. uv rebuilds this on next \
                         `uv sync` or `uv pip install` — nothing in your projects is affected.",
                        "Moved to Trash. uv will re-download packages on next install \
                         (first install after cleanup is slower; subsequent are normal).",
                        None,
                    ));
                }
                Ok(_) => {}  // under 10 MB — not worth surfacing
                Err(e) => errors.push(ScanError {
                    scanner: "uv cache".into(),
                    path: candidate.to_string_lossy().into_owned(),
                    reason: format!("{}", e),
                }),
            }
        }
        ScanOutcome { items, errors }
    }
}

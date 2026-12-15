use crate::models::{Category, RiskLevel, ScanError, ScanItem};
use crate::platform;
use crate::scanners::{ScanContext, ScanOutcome, Scanner};

/// npm cache — downloaded package data. npm re-downloads on demand.
/// Cross-platform: uses the platform home directory, same relative subpath.
pub struct NpmCacheScanner;

impl Scanner for NpmCacheScanner {
    fn name(&self) -> &'static str { "npm cache" }
    fn runs_in(&self, mode: crate::models::ScanMode) -> bool {
        matches!(mode, crate::models::ScanMode::Quick | crate::models::ScanMode::Deep | crate::models::ScanMode::FullSystem)
    }

    fn scan(&self, ctx: &ScanContext) -> ScanOutcome {
        let home = platform::home();
        let candidate = home.join(".npm");
        let mut items = Vec::new();
        let mut errors = Vec::new();

        if !candidate.exists() {
            return ScanOutcome { items, errors };
        }

        match ctx.measured_size(&candidate) {
            Ok(size) if size >= 10 * 1024 * 1024 => {
                items.push(ScanItem::new(
                    candidate.to_string_lossy().into_owned(),
                    size,
                    "npm cache",
                    Category::PackageManager,
                    RiskLevel::SafeToClean,
                    "Temporary downloaded package data. npm re-downloads packages as needed.",
                    "Moved to Trash. npm will rebuild the cache on next install.",
                    None,
                ));
            }
            Ok(_) => {}  // too small to bother
            Err(e) => errors.push(ScanError {
                scanner: "npm cache".into(),
                path: candidate.to_string_lossy().into_owned(),
                reason: format!("{}", e),
            }),
        }

        ScanOutcome { items, errors }
    }
}

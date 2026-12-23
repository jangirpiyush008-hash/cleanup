use crate::models::{Category, RiskLevel, ScanError, ScanItem};
use crate::platform;
use crate::scanners::{ScanContext, ScanOutcome, Scanner};

/// Application logs the user owns. macOS: ~/Library/Logs.
/// Windows: no comparable single directory — we skip.
pub struct LogsScanner;

impl Scanner for LogsScanner {
    fn name(&self) -> &'static str { "Application logs" }
    fn runs_in(&self, mode: crate::models::ScanMode) -> bool {
        matches!(mode, crate::models::ScanMode::Quick | crate::models::ScanMode::Deep | crate::models::ScanMode::FullSystem)
    }

    fn scan(&self, ctx: &ScanContext) -> ScanOutcome {
        let home = platform::home();
        let mut items = Vec::new();
        let mut errors = Vec::new();

        #[cfg(target_os = "macos")]
        let logs_root = home.join("Library").join("Logs");
        #[cfg(not(target_os = "macos"))]
        let logs_root: std::path::PathBuf = home.join(".log-does-not-exist");

        if !logs_root.exists() {
            return ScanOutcome { items, errors };
        }

        // v4: one row per app, never the Logs folder itself, and never
        // DiagnosticReports (macOS stops saving crash reports without it;
        // old reports have their own scanner).
        match std::fs::read_dir(&logs_root) {
            Ok(rd) => {
                for e in rd.flatten() {
                    if ctx.is_cancelled() { break; }
                    let path = e.path();
                    let name = e.file_name().to_string_lossy().into_owned();
                    if name.starts_with('.') || name == "DiagnosticReports" { continue; }
                    let Ok(ft) = e.file_type() else { continue };
                    if ft.is_symlink() { continue; }
                    let Ok(size) = ctx.measured_size(&path) else { ctx.note_skipped_other(); continue };
                    if size < 5 * 1024 * 1024 { continue; }
                    items.push(ScanItem::new(
                        path.to_string_lossy().into_owned(),
                        size,
                        format!("Logs: {}", name),
                        Category::Logs,
                        RiskLevel::SafeToClean,
                        "Diagnostic text an app wrote about itself. Only useful while you are looking into a problem.",
                        "Moved to Trash. The app writes new logs as it runs.",
                        None,
                    ));
                }
            }
            Err(e) => errors.push(ScanError {
                scanner: "Application logs".into(),
                path: logs_root.to_string_lossy().into_owned(),
                reason: format!("{}", e),
            }),
        }
        ScanOutcome { items, errors }
    }
}

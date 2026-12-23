// Every category has a Scanner. Scanners are read-only, side-effect free,
// and return ScanItems + optional ScanErrors. Failures never abort the
// whole scan — one bad path is one skipped entry, not a crash.
//
// Phase 2 changes:
// - Every scanner now receives a `&ScanContext` giving it cancellation,
//   a shared size cache, and coverage counters.
// - Scanners declare which `ScanMode`s they participate in via
//   `runs_in`. Default: Deep + FullSystem.

use crate::models::{ScanError, ScanItem, ScanMode};

pub mod context;
pub use context::ScanContext;

pub mod application_inventory;
pub mod whatsapp_analyzer;
pub mod messaging_apps;
pub mod browser_data;
pub mod photo_library;
pub mod duplicates;
pub mod near_duplicates;
pub mod storage_explorer;
pub mod npm_cache;
pub mod browser_cache;
pub mod temp_files;
pub mod app_cache;
pub mod logs;
pub mod dev_cache;
pub mod homebrew;
pub mod xcode_sims;
pub mod docker;
pub mod ios_backups;
pub mod editor_cache;
pub mod large_files;
pub mod uv_cache;
pub mod whatsapp_protected;
pub mod app_remnants;
pub mod leftovers;
pub mod merge;
pub mod tool_caches;

pub struct ScanOutcome {
    pub items: Vec<ScanItem>,
    pub errors: Vec<ScanError>,
}

pub trait Scanner: Send + Sync {
    fn name(&self) -> &'static str;
    fn scan(&self, ctx: &ScanContext) -> ScanOutcome;

    /// Which modes this scanner runs in. Default: Deep + FullSystem.
    /// Quick-mode scanners override to add `ScanMode::Quick`.
    fn runs_in(&self, mode: ScanMode) -> bool {
        matches!(mode, ScanMode::Deep | ScanMode::FullSystem)
    }
}

/// Every scanner, in registration order. Used by `scanners_for_mode`.
/// Adding a new scanner: implement Scanner, then append here.
pub fn all_scanners() -> Vec<Box<dyn Scanner>> {
    vec![
        Box::new(npm_cache::NpmCacheScanner),
        Box::new(browser_cache::BrowserCacheScanner),
        Box::new(temp_files::TempFilesScanner),
        Box::new(app_cache::AppCacheScanner),
        Box::new(logs::LogsScanner),
        Box::new(dev_cache::DevCacheScanner),
        Box::new(homebrew::HomebrewScanner),
        Box::new(xcode_sims::XcodeSimulatorsScanner),
        Box::new(docker::DockerScanner),
        Box::new(ios_backups::IosBackupsScanner),
        Box::new(editor_cache::EditorCacheScanner),
        Box::new(large_files::LargeFilesScanner),
        Box::new(uv_cache::UvCacheScanner),
        Box::new(whatsapp_protected::WhatsAppProtectedScanner),
        // v4
        Box::new(tool_caches::ToolCachesScanner),
        Box::new(leftovers::InstallersScanner),
        Box::new(leftovers::CrashReportsScanner),
        Box::new(leftovers::AppEngineCachesScanner),
        // v3.1: Full System only — makes Full System genuinely deeper than Deep.
        Box::new(app_remnants::AppRemnantsScanner),
    ]
}

pub fn scanners_for_mode(mode: ScanMode) -> Vec<Box<dyn Scanner>> {
    all_scanners().into_iter().filter(|s| s.runs_in(mode)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    // v3.1: Deep runs every scanner except the Full-System-only ones;
    // Full System runs all of them and is strictly more thorough than Deep
    // (the audit found they used to be identical).
    #[test]
    fn deep_mode_runs_every_scanner_except_full_system_only() {
        let deep: Vec<&'static str> = scanners_for_mode(ScanMode::Deep).iter().map(|s| s.name()).collect();
        assert_eq!(deep.len(), all_scanners().len() - 1);
        assert!(!deep.contains(&"Uninstalled app leftovers"));
    }

    #[test]
    fn full_system_mode_runs_every_scanner_and_more_than_deep() {
        assert_eq!(scanners_for_mode(ScanMode::FullSystem).len(), all_scanners().len());
        assert!(scanners_for_mode(ScanMode::FullSystem).len() > scanners_for_mode(ScanMode::Deep).len());
    }

    #[test]
    fn quick_mode_includes_fast_scanners_only() {
        let names: Vec<&'static str> = scanners_for_mode(ScanMode::Quick)
            .iter()
            .map(|s| s.name())
            .collect();
        // At least npm, browser, temp, logs must be in Quick.
        assert!(names.iter().any(|n| n.contains("npm")), "quick must include npm");
        assert!(names.iter().any(|n| n.contains("Browser")), "quick must include browser caches");
        assert!(names.iter().any(|n| n.contains("Temp") || n.contains("temp")), "quick must include temp");
        assert!(names.iter().any(|n| n.contains("Log") || n.contains("log")), "quick must include logs");
        // Heavy scanners (duplicates, large files, xcode sims) must NOT be in Quick.
        assert!(!names.iter().any(|n| n.contains("Large")), "Quick must not include Large files");
        assert!(!names.iter().any(|n| n.contains("simulator") || n.contains("Xcode")),
            "Quick must not include Xcode simulators");
        assert!(!names.iter().any(|n| n.contains("Docker") || n.contains("docker")),
            "Quick must not include Docker");
        // And Quick must be a strict subset of Deep.
        assert!(scanners_for_mode(ScanMode::Quick).len() < scanners_for_mode(ScanMode::Deep).len());
    }

    #[test]
    fn custom_folder_and_external_drive_run_large_files_only() {
        // Phase 9: these modes used to select zero scanners. Large files is
        // the first scanner that walks `ctx.custom_root`; the rest target
        // fixed system locations and must not run against a user folder.
        for mode in [ScanMode::CustomFolder, ScanMode::ExternalDrive] {
            let names: Vec<&'static str> = scanners_for_mode(mode).iter().map(|s| s.name()).collect();
            assert_eq!(names, vec!["Large files"], "{:?}", mode);
        }
    }
}

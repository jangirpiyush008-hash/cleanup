// v4: three small finders for things that pile up unnoticed.
//
//   Installers     disk images and packages in Downloads. Your own files, so
//                  always Review, listed one by one, and only when the app
//                  they install can't be told from a document otherwise.
//   Crash reports  report files, never the folder: macOS stops saving
//                  reports if DiagnosticReports itself disappears.
//   Updates and    Electron apps' browser-engine caches and the packages
//   app caches     updaters leave behind.

use crate::models::{Category, RiskLevel, ScanItem};
use crate::scanners::{ScanContext, ScanOutcome, Scanner};
use std::path::Path;

const DAY: i64 = 86_400;

pub struct InstallersScanner;
pub struct CrashReportsScanner;
pub struct AppEngineCachesScanner;

fn age_days(p: &Path, now: i64) -> Option<i64> {
    let md = std::fs::symlink_metadata(p).ok()?;
    crate::safety::measure::mtime(&md).map(|m| (now - m) / DAY)
}

fn path_s(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

// ─── Installers ───────────────────────────────────────────────────

pub fn find_installers(dir: &Path, now: i64, min: u64) -> Vec<ScanItem> {
    const EXT: &[(&str, &str)] = &[("dmg", "disk image"), ("pkg", "installer package"), ("mpkg", "installer package"), ("xip", "signed archive"), ("iso", "disc image"), ("msi", "installer"), ("msix", "installer")];
    let Ok(rd) = std::fs::read_dir(dir) else { return vec![] };
    let mut out = Vec::new();
    for e in rd.flatten() {
        let p = e.path();
        let Ok(md) = std::fs::symlink_metadata(&p) else { continue };
        if !md.is_file() || md.len() < min {
            continue;
        }
        let ext = p.extension().map(|x| x.to_string_lossy().to_lowercase()).unwrap_or_default();
        let Some((_, what)) = EXT.iter().find(|(x, _)| *x == ext) else { continue };
        let days = age_days(&p, now).unwrap_or(0);
        if days < 7 {
            continue; // probably about to be used
        }
        let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        out.push(ScanItem::new(
            path_s(&p), md.len(), name, Category::Installer, RiskLevel::Review,
            format!("A {} in your Downloads folder, not changed for {} days. If the app is installed, it is no longer needed. Some disk images hold documents, so check it first.", what, days),
            "Put it back from History, or download it again.", None,
        ));
    }
    out
}

impl Scanner for InstallersScanner {
    fn name(&self) -> &'static str { "Old installers" }
    fn scan(&self, _: &ScanContext) -> ScanOutcome {
        let dir = dirs::download_dir().unwrap_or_else(|| crate::platform::home().join("Downloads"));
        ScanOutcome { items: find_installers(&dir, chrono::Utc::now().timestamp(), 1024 * 1024), errors: vec![] }
    }
}

// ─── Crash reports ────────────────────────────────────────────────

pub fn find_crash_reports(home: &Path, now: i64) -> Vec<ScanItem> {
    const EXT: &[&str] = &["ips", "crash", "diag", "hang", "spin", "panic", "dmp"];
    let mut out = Vec::new();
    for rel in ["Library/Logs/DiagnosticReports", "Library/Logs/DiagnosticReports/Retired", "Library/Application Support/CrashReporter", "AppData/Local/CrashDumps"] {
        let Ok(rd) = std::fs::read_dir(home.join(rel)) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            let Ok(md) = std::fs::symlink_metadata(&p) else { continue };
            let ext = p.extension().map(|x| x.to_string_lossy().to_lowercase()).unwrap_or_default();
            if !md.is_file() || !EXT.contains(&ext.as_str()) || age_days(&p, now).unwrap_or(0) < 30 {
                continue;
            }
            let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            out.push(ScanItem::new(
                path_s(&p), md.len(), name, Category::CrashReport, RiskLevel::SafeToClean,
                "A crash report older than 30 days. Only useful if you are still looking into that crash or were asked to send it.",
                "Put it back from History.", None,
            ));
        }
    }
    out.sort_by(|a, b| b.size.cmp(&a.size));
    out.truncate(300);
    out
}

impl Scanner for CrashReportsScanner {
    fn name(&self) -> &'static str { "Crash reports" }
    fn scan(&self, _: &ScanContext) -> ScanOutcome {
        ScanOutcome { items: find_crash_reports(&crate::platform::home(), chrono::Utc::now().timestamp()), errors: vec![] }
    }
}

// ─── Electron caches and leftover updates ─────────────────────────

/// Chromium engine caches inside an Electron app's data folder. Everything
/// else there (Local Storage, IndexedDB, databases, settings) is user data.
const ENGINE: &[&str] = &["Cache", "Code Cache", "GPUCache", "DawnCache", "DawnGraphiteCache", "DawnWebGPUCache", "ShaderCache", "GrShaderCache", "CachedData"];

pub fn find_engine_caches(ctx: &ScanContext, home: &Path, min: u64) -> Vec<ScanItem> {
    let mut out = Vec::new();
    for base in ["Library/Application Support", "AppData/Roaming"] {
        let Ok(rd) = std::fs::read_dir(home.join(base)) else { continue };
        for e in rd.flatten() {
            if ctx.is_cancelled() {
                return out;
            }
            let app = e.path();
            if !e.file_type().map_or(false, |t| t.is_dir()) {
                continue;
            }
            // Only a folder with the Electron layout, never one that merely
            // has something called "Cache" in it.
            if !(app.join("Local Storage").is_dir() && app.join("Preferences").is_file()) {
                continue;
            }
            let name = e.file_name().to_string_lossy().into_owned();
            for c in ENGINE {
                let p = app.join(c);
                if !std::fs::symlink_metadata(&p).map_or(false, |m| m.is_dir()) {
                    continue;
                }
                let Ok(size) = ctx.measured_size(&p) else { continue };
                if size >= min {
                    out.push(ScanItem::new(
                        path_s(&p), size, format!("{}: {}", name, c), Category::ApplicationCache, RiskLevel::SafeToClean,
                        format!("Web page and code cache of {}. Your settings, sign-in and documents are kept in other folders and are not touched.", name),
                        "The app fills it again as you use it.", Some(name.clone()),
                    ));
                }
            }
        }
    }
    // Squirrel leaves downloaded updates in "<bundle id>.ShipIt".
    if let Ok(rd) = std::fs::read_dir(home.join("Library/Caches")) {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if !name.ends_with(".ShipIt") || !e.file_type().map_or(false, |t| t.is_dir()) {
                continue;
            }
            let Ok(size) = ctx.measured_size(&e.path()) else { continue };
            if size >= min {
                out.push(ScanItem::new(
                    path_s(&e.path()), size, format!("Update leftovers: {}", name.trim_end_matches(".ShipIt")), Category::ApplicationCache, RiskLevel::Review,
                    "Update files the app's updater downloaded. If an update is waiting to be installed, it is downloaded again.",
                    "The app downloads the update again.", None,
                ));
            }
        }
    }
    out
}

impl Scanner for AppEngineCachesScanner {
    fn name(&self) -> &'static str { "App web caches and updates" }
    fn scan(&self, ctx: &ScanContext) -> ScanOutcome {
        ScanOutcome { items: find_engine_caches(ctx, &crate::platform::home(), 10 * 1024 * 1024), errors: vec![] }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn tmp() -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("mc-left-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&d).unwrap();
        d
    }
    fn put(p: std::path::PathBuf) {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, vec![1u8; 100]).unwrap();
    }
    const LATER: i64 = 60 * DAY;

    #[test]
    fn installers_are_review_old_and_never_documents() {
        let d = tmp();
        for f in ["App.dmg", "tool.PKG", "taxes.pdf", "photos.zip"] {
            put(d.join(f));
        }
        let now = chrono::Utc::now().timestamp();
        assert!(find_installers(&d, now, 1).is_empty(), "fresh downloads are left alone");
        let mut n: Vec<_> = find_installers(&d, now + LATER, 1).into_iter().map(|i| { assert_eq!(i.risk, RiskLevel::Review); i.display_name }).collect();
        n.sort();
        assert_eq!(n, ["App.dmg", "tool.PKG"]);
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn crash_reports_lists_files_never_the_folder() {
        let h = tmp();
        put(h.join("Library/Logs/DiagnosticReports/App-2024.ips"));
        put(h.join("Library/Logs/DiagnosticReports/notes.txt"));
        let r = find_crash_reports(&h, chrono::Utc::now().timestamp() + LATER);
        assert_eq!(r.len(), 1);
        assert!(r[0].path.ends_with("App-2024.ips"));
        fs::remove_dir_all(h).unwrap();
    }

    #[test]
    fn engine_caches_need_the_electron_layout_and_skip_user_data() {
        let h = tmp();
        let a = h.join("Library/Application Support/Chatty");
        for f in ["Cache/x", "IndexedDB/y", "Local Storage/z"] {
            put(a.join(f));
        }
        put(h.join("Library/Application Support/Plain/Cache/user-stuff"));
        let ctx = ScanContext::for_tests();
        assert!(find_engine_caches(&ctx, &h, 1).is_empty());
        put(a.join("Preferences"));
        let r = find_engine_caches(&ctx, &h, 1);
        assert_eq!(r.len(), 1);
        assert!(r[0].path.ends_with("Chatty/Cache"));
        assert_eq!(r[0].requires_app_closed.as_deref(), Some("Chatty"));
        fs::remove_dir_all(h).unwrap();
    }
}

// v3.1: leftovers of uninstalled apps (Full System scans only).
//
// A folder in ~/Library/{Application Support, Caches, Logs, Saved
// Application State, HTTPStorages, WebKit} becomes a cleanup candidate only
// when ALL of these hold:
//   - its name is a reverse-DNS app identifier (com.vendor.App),
//   - it is not Apple's,
//   - no installed app has that identifier, a helper of it, or the same
//     vendor (apps are discovered dynamically from every application
//     folder, Info.plist only),
//   - no running program's path mentions it,
//   - it hasn't changed in 30 days (something still writing to it is in use),
//   - it is at least 1 MB.
// Even then it is **Review**, never Safe: the app may live somewhere Mac
// Cleaner doesn't look. Containers and Group Containers are never offered
// (macOS protects them and they can hold documents); v4 lists orphaned ones
// as Protected so they are at least visible.

use crate::discovery::attribution::{self, AppIndex, Attribution};
use crate::models::{Category, RiskLevel, ScanItem};
use crate::platform;
use crate::scanners::{ScanContext, ScanOutcome, Scanner};
use std::path::{Path, PathBuf};

pub struct AppRemnantsScanner;

const KINDS: &[(&str, &str)] = &[
    ("Library/Application Support", "app data"),
    ("Library/Caches", "cache"),
    ("Library/Logs", "logs"),
    ("Library/Saved Application State", "saved window state"),
    ("Library/HTTPStorages", "web storage"),
    ("Library/WebKit", "web data"),
    ("Library/Containers", CONTAINER),
];
const CONTAINER: &str = "sandbox container";
const MIN_BYTES: u64 = 1024 * 1024;
const QUIET_DAYS: i64 = 30;

impl Scanner for AppRemnantsScanner {
    fn name(&self) -> &'static str {
        "Uninstalled app leftovers"
    }

    fn runs_in(&self, mode: crate::models::ScanMode) -> bool {
        mode == crate::models::ScanMode::FullSystem
    }

    fn scan(&self, ctx: &ScanContext) -> ScanOutcome {
        let home = platform::home();
        let cancel = ctx.cancel.clone();
        let apps = attribution::discover_apps(&attribution::app_roots(&home), &move || cancel.load(std::sync::atomic::Ordering::Relaxed));
        let index = AppIndex::new(apps);
        let running: Vec<String> = running_paths();
        ScanOutcome { items: find(ctx, &home, &index, &running, chrono::Utc::now().timestamp()), errors: vec![] }
    }
}

fn running_paths() -> Vec<String> {
    use sysinfo::{ProcessesToUpdate, System};
    let mut sys = System::new();
    sys.refresh_processes(ProcessesToUpdate::All);
    sys.processes()
        .values()
        .filter_map(|p| p.exe().map(|e| e.to_string_lossy().to_ascii_lowercase()))
        .collect()
}

fn mtime(p: &Path) -> Option<i64> {
    let md = std::fs::symlink_metadata(p).ok()?;
    let t = md.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?;
    Some(t.as_secs() as i64)
}

pub fn find(ctx: &ScanContext, home: &Path, index: &AppIndex, running: &[String], now: i64) -> Vec<ScanItem> {
    let mut items = Vec::new();
    for (rel, what) in KINDS {
        let base = home.join(rel);
        let Ok(rd) = std::fs::read_dir(&base) else { continue };
        ctx.note_discovered(1);
        for e in rd.flatten() {
            if ctx.is_cancelled() {
                return items;
            }
            let Ok(ft) = e.file_type() else { continue };
            if !ft.is_dir() || ft.is_symlink() {
                continue;
            }
            let name = e.file_name().to_string_lossy().into_owned();
            if index.attribute_name(&name) != Attribution::Remnant {
                continue;
            }
            let lower = name.to_ascii_lowercase();
            if running.iter().any(|r| r.contains(&lower)) {
                continue;
            }
            let p: PathBuf = e.path();
            match mtime(&p) {
                Some(t) if now - t >= QUIET_DAYS * 86_400 => {}
                _ => continue,
            }
            let size = match ctx.measured_size(&p) {
                Ok(s) => s,
                Err(_) => continue,
            };
            if size < MIN_BYTES {
                continue;
            }
            if *what == CONTAINER {
                items.push(ScanItem::new(
                    p.to_string_lossy().into_owned(),
                    size,
                    format!("{} ({}, app not installed)", name, what),
                    Category::AppLeftover,
                    RiskLevel::Protected,
                    "No installed app uses this container. It can still hold documents you made in that app, and macOS guards it, so MacBot only shows it. Open it in Finder to look inside.",
                    "MacBot does not remove containers.",
                    None,
                ));
                continue;
            }
            let category = if *what == "cache" { Category::ApplicationCache } else { Category::AppLeftover };
            items.push(ScanItem::new(
                p.to_string_lossy().into_owned(),
                size,
                format!("{} ({}, app not installed)", name, what),
                category,
                RiskLevel::Review,
                format!(
                    "No installed app uses the identifier \"{}\", and nothing has changed in this folder for at least {} days. \
                     It is probably left over from an app you removed. If you still use that app from another location \
                     (an external drive, a downloads folder), keep it.",
                    name, QUIET_DAYS
                ),
                "Goes to the Trash. Put it back from the Trash if the app needs it again.",
                None,
            ));
        }
    }
    items
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::discovery::attribution::AppIdentity;

    #[test]
    fn only_old_unowned_reverse_dns_folders_are_offered_as_review() {
        let home = std::env::temp_dir().join(format!("mc-remn-{}", uuid::Uuid::new_v4()));
        let mk = |rel: &str| {
            let d = home.join(rel);
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join("blob"), vec![0u8; 2 * 1024 * 1024]).unwrap();
            d
        };
        mk("Library/Application Support/com.gone.OldApp");
        mk("Library/Application Support/com.installed.App");
        mk("Library/Application Support/com.apple.something");
        mk("Library/Application Support/Plain Folder");
        mk("Library/Caches/com.gone.Other");
        mk("Library/Caches/com.running.tool");
        let index = AppIndex::new(vec![AppIdentity {
            name: "App".into(),
            bundle_id: Some("com.installed.App".into()),
            version: None,
            path: "/Applications/App.app".into(),
            system: false,
        }]);
        let ctx = ScanContext::for_tests();
        let running = vec!["/usr/local/bin/com.running.tool".to_string()];
        // "now" far in the future: every folder counts as quiet.
        let future = chrono::Utc::now().timestamp() + 365 * 86_400;
        let items = find(&ctx, &home, &index, &running, future);
        let mut names: Vec<String> = items.iter().map(|i| Path::new(&i.path).file_name().unwrap().to_string_lossy().into_owned()).collect();
        names.sort();
        assert_eq!(names, vec!["com.gone.OldApp", "com.gone.Other"]);
        assert!(items.iter().all(|i| i.risk == RiskLevel::Review));
        // Recently changed folders are never offered.
        assert!(find(&ctx, &home, &index, &running, chrono::Utc::now().timestamp()).is_empty());
        std::fs::remove_dir_all(home).ok();
    }
}

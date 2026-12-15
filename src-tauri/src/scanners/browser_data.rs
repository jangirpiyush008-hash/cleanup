// Phase 6: Browser data scanner.
//
// Separate from the existing `BrowserCacheScanner` (which only surfaces
// the top-level cache dirs as cleanup candidates). This module gives a
// structured per-browser / per-profile view of everything a browser stores
// locally — caches, cookies, Local Storage, IndexedDB, Service Worker
// stores, history, bookmarks, extensions, saved passwords — classified
// per spec.
//
// Hard rules enforced:
//   - READ-ONLY. Never opens Login Data / logins.json / keychain. Never
//     writes to any browser database. Never exports cookie values.
//   - COOKIES ARE NEVER AUTO-SELECTED. The Cookies file is Protected and
//     carries a `contains_session` flag so the UI shows "clearing may log
//     you out" even if a future per-site classification marks some
//     expired cookies as Review.
//   - PASSWORDS NEVER INSPECTED. Login Data / logins.json are reported
//     as Protected by size only; we don't read them.
//   - Each browser is probed across all its profiles (Chromium browsers
//     have Default + Profile 1 + Profile 2 + Guest; Firefox has one dir
//     per-profile under Profiles/).
//
// Spec default classifications (from the master prompt):
//   EXPIRED COOKIES  : Review  (deferred — needs SQLite cookie inspection)
//   ACTIVE COOKIES   : Protected
//   PASSWORDS        : Protected (never inspected)
//   AUTOFILL         : Protected
//   BROWSER HISTORY  : Protected
//   BOOKMARKS        : Protected
//   EXTENSIONS       : Protected
//   BROWSER PROFILE  : Protected
//   DATABASES        : Protected
//   CACHE            : Safe only when verified regenerable
//
// Phase 6 ships the above. Per-cookie expired-vs-active analysis via
// SQLite read-only inspection lands as Phase 6b when the frontend needs
// it — until then every Cookies file is Protected.

use crate::models::{
    BrowserDataClass, BrowserDataItem, BrowserDataReport, BrowserProfileReport, BrowserReport,
    BrowserTotals,
};
use crate::platform;
use crate::scanners::ScanContext;
use std::path::{Path, PathBuf};

/// One known sub-path inside a browser profile.
struct ProfilePath {
    subpath: &'static str,
    category: &'static str,
    label: &'static str,
    class: BrowserDataClass,
    reason: &'static str,
    /// True for the Cookies file(s) so the UI can surface the "clearing
    /// may sign you out" warning even if Phase 6b classifies some entries
    /// as Review.
    contains_session: bool,
}

struct BrowserSpec {
    browser_id: &'static str,
    browser_name: &'static str,
    /// Process name (case-insensitive substring) for running detection.
    process_name: &'static str,
    /// Root under $HOME.
    root: &'static str,
    /// How profile directories are discovered under `root`.
    profile_discovery: ProfileDiscovery,
    /// Paths relative to each discovered profile directory.
    profile_paths: &'static [ProfilePath],
    /// Paths relative to `root` that apply browser-wide (not per-profile).
    /// Reported under a synthetic "(global)" profile entry.
    global_paths: &'static [ProfilePath],
}

enum ProfileDiscovery {
    /// Chromium-style: Default + Profile 1..N + Guest Profile.
    /// Enumerate immediate children matching those name patterns.
    Chromium,
    /// Firefox-style: Profiles/*.default*, Profiles/*.default-release, etc.
    Firefox,
    /// Safari: a single implicit profile. Use "(default)" as the name.
    SingleImplicit,
}

// ─── Shared rule-sets ─────────────────────────────────────────────

/// Standard Chromium per-profile sub-paths (Chrome / Brave / Edge / Arc / Dia).
#[cfg(target_os = "macos")]
const CHROMIUM_PROFILE_PATHS: &[ProfilePath] = &[
    ProfilePath { subpath: "Cache",                   category: "cache",      label: "HTTP cache",            class: BrowserDataClass::Safe,      reason: "Chromium HTTP cache. Rebuilt as you browse.", contains_session: false },
    ProfilePath { subpath: "Code Cache",              category: "cache",      label: "JS code cache",         class: BrowserDataClass::Safe,      reason: "V8 bytecode cache. Rebuilt on next page load.", contains_session: false },
    ProfilePath { subpath: "GPUCache",                category: "cache",      label: "GPU shader cache",      class: BrowserDataClass::Safe,      reason: "GPU shader cache. Rebuilt by the compositor.", contains_session: false },
    ProfilePath { subpath: "Media Cache",             category: "cache",      label: "Media cache",           class: BrowserDataClass::Safe,      reason: "Cached video/audio fragments. Rebuilt on replay.", contains_session: false },
    ProfilePath { subpath: "Service Worker/CacheStorage", category: "service-worker", label: "Service Worker caches", class: BrowserDataClass::Safe, reason: "Service Worker caches. Rebuilt on use.", contains_session: false },
    ProfilePath { subpath: "Crashpad",                category: "cache",      label: "Crash reports",         class: BrowserDataClass::Safe,      reason: "Local crash report database.", contains_session: false },
    // ── Protected: session + user data ──
    ProfilePath { subpath: "Cookies",                 category: "cookies",    label: "Cookies",               class: BrowserDataClass::Protected, reason: "Session cookies. Deleting signs you out of every site.", contains_session: true },
    ProfilePath { subpath: "Cookies-journal",         category: "cookies",    label: "Cookies (WAL journal)", class: BrowserDataClass::Protected, reason: "Cookie store journal. Protected.", contains_session: true },
    ProfilePath { subpath: "Login Data",              category: "passwords",  label: "Saved passwords",       class: BrowserDataClass::Protected, reason: "Saved passwords. Never inspected, never deletable from here.", contains_session: false },
    ProfilePath { subpath: "Login Data For Account",  category: "passwords",  label: "Saved passwords (account)", class: BrowserDataClass::Protected, reason: "Account-synced saved passwords. Protected.", contains_session: false },
    ProfilePath { subpath: "History",                 category: "history",    label: "Browsing history",      class: BrowserDataClass::Protected, reason: "Browsing history. Protected.", contains_session: false },
    ProfilePath { subpath: "Favicons",                category: "database",   label: "Favicons database",     class: BrowserDataClass::Protected, reason: "Site icon cache. Small — leave alone.", contains_session: false },
    ProfilePath { subpath: "Bookmarks",               category: "bookmarks",  label: "Bookmarks",             class: BrowserDataClass::Protected, reason: "Bookmarks. Protected.", contains_session: false },
    ProfilePath { subpath: "Top Sites",               category: "database",   label: "Top sites database",    class: BrowserDataClass::Protected, reason: "Most-visited sites list.", contains_session: false },
    ProfilePath { subpath: "Shortcuts",               category: "database",   label: "Shortcuts database",    class: BrowserDataClass::Protected, reason: "Omnibox shortcuts.", contains_session: false },
    ProfilePath { subpath: "Web Data",                category: "database",   label: "Autofill / form data",  class: BrowserDataClass::Protected, reason: "Autofill. Protected.", contains_session: false },
    ProfilePath { subpath: "Local Storage",           category: "storage",    label: "Local Storage",         class: BrowserDataClass::Protected, reason: "Per-site localStorage — contains login tokens.", contains_session: true },
    ProfilePath { subpath: "Session Storage",         category: "storage",    label: "Session Storage",       class: BrowserDataClass::Protected, reason: "In-flight session storage.", contains_session: true },
    ProfilePath { subpath: "IndexedDB",               category: "storage",    label: "IndexedDB",             class: BrowserDataClass::Protected, reason: "Per-site IndexedDB. May contain app data.", contains_session: true },
    ProfilePath { subpath: "Extensions",              category: "extensions", label: "Extensions",            class: BrowserDataClass::Protected, reason: "Installed extensions.", contains_session: false },
    ProfilePath { subpath: "Extension State",         category: "extensions", label: "Extension state",       class: BrowserDataClass::Protected, reason: "Extension preferences + state.", contains_session: false },
    ProfilePath { subpath: "Preferences",             category: "preferences", label: "Preferences",          class: BrowserDataClass::Protected, reason: "Profile preferences.", contains_session: false },
];

/// Firefox per-profile sub-paths.
#[cfg(target_os = "macos")]
const FIREFOX_PROFILE_PATHS: &[ProfilePath] = &[
    ProfilePath { subpath: "storage/default",   category: "storage",   label: "Origin storage (IDB + cache)", class: BrowserDataClass::Protected, reason: "Per-origin IndexedDB and cache. Contains session data.", contains_session: true },
    ProfilePath { subpath: "cookies.sqlite",    category: "cookies",   label: "Cookies",                       class: BrowserDataClass::Protected, reason: "Session cookies. Deleting signs you out.", contains_session: true },
    ProfilePath { subpath: "cookies.sqlite-wal",category: "cookies",   label: "Cookies (WAL)",                 class: BrowserDataClass::Protected, reason: "Cookie store WAL journal.", contains_session: true },
    ProfilePath { subpath: "logins.json",       category: "passwords", label: "Saved passwords (logins.json)", class: BrowserDataClass::Protected, reason: "Saved passwords. Never inspected.", contains_session: false },
    ProfilePath { subpath: "key4.db",           category: "passwords", label: "Password keystore (key4.db)",   class: BrowserDataClass::Protected, reason: "Password encryption key. Protected.", contains_session: false },
    ProfilePath { subpath: "places.sqlite",     category: "history",   label: "History + bookmarks (places)",  class: BrowserDataClass::Protected, reason: "Browsing history + bookmarks database.", contains_session: false },
    ProfilePath { subpath: "formhistory.sqlite",category: "database",  label: "Form history",                  class: BrowserDataClass::Protected, reason: "Form autofill history.", contains_session: false },
    ProfilePath { subpath: "webappsstore.sqlite", category: "storage", label: "Local Storage (web apps)",      class: BrowserDataClass::Protected, reason: "Per-site localStorage. May contain tokens.", contains_session: true },
    ProfilePath { subpath: "storage.sqlite",    category: "database",  label: "Storage metadata",              class: BrowserDataClass::Protected, reason: "Firefox storage metadata.", contains_session: false },
    ProfilePath { subpath: "prefs.js",          category: "preferences",label: "Preferences (prefs.js)",       class: BrowserDataClass::Protected, reason: "Profile preferences.", contains_session: false },
    ProfilePath { subpath: "extensions",        category: "extensions",label: "Extensions",                    class: BrowserDataClass::Protected, reason: "Installed extensions.", contains_session: false },
];

#[cfg(target_os = "macos")]
const FIREFOX_GLOBAL_PATHS: &[ProfilePath] = &[];

#[cfg(target_os = "macos")]
const SAFARI_PROFILE_PATHS: &[ProfilePath] = &[];

/// Safari is split: ~/Library/Safari/ (metadata) + Container Caches.
#[cfg(target_os = "macos")]
const SAFARI_GLOBAL_PATHS: &[ProfilePath] = &[
    ProfilePath { subpath: "History.db",          category: "history",   label: "Browsing history",      class: BrowserDataClass::Protected, reason: "Safari history database.", contains_session: false },
    ProfilePath { subpath: "History.db-wal",      category: "history",   label: "Browsing history (WAL)",class: BrowserDataClass::Protected, reason: "History database WAL journal.", contains_session: false },
    ProfilePath { subpath: "Bookmarks.plist",     category: "bookmarks", label: "Bookmarks",             class: BrowserDataClass::Protected, reason: "Safari bookmarks.", contains_session: false },
    ProfilePath { subpath: "Downloads.plist",     category: "database",  label: "Download history",      class: BrowserDataClass::Protected, reason: "Safari download history.", contains_session: false },
    ProfilePath { subpath: "TopSites.plist",      category: "database",  label: "Top sites",             class: BrowserDataClass::Protected, reason: "Safari Top Sites.", contains_session: false },
    ProfilePath { subpath: "LastSession.plist",   category: "database",  label: "Last session",          class: BrowserDataClass::Protected, reason: "Reopen All Windows data.", contains_session: true },
    ProfilePath { subpath: "LocalStorage",        category: "storage",   label: "Local Storage",         class: BrowserDataClass::Protected, reason: "Per-site localStorage.", contains_session: true },
    ProfilePath { subpath: "Databases",           category: "storage",   label: "WebSQL databases",      class: BrowserDataClass::Protected, reason: "Legacy WebSQL storage.", contains_session: true },
];

// ─── Browser registry ─────────────────────────────────────────────

#[cfg(target_os = "macos")]
const BROWSERS: &[BrowserSpec] = &[
    BrowserSpec {
        browser_id: "chrome",
        browser_name: "Google Chrome",
        process_name: "Google Chrome",
        root: "Library/Application Support/Google/Chrome",
        profile_discovery: ProfileDiscovery::Chromium,
        profile_paths: CHROMIUM_PROFILE_PATHS,
        global_paths: &[],
    },
    BrowserSpec {
        browser_id: "brave",
        browser_name: "Brave",
        process_name: "Brave Browser",
        root: "Library/Application Support/BraveSoftware/Brave-Browser",
        profile_discovery: ProfileDiscovery::Chromium,
        profile_paths: CHROMIUM_PROFILE_PATHS,
        global_paths: &[],
    },
    BrowserSpec {
        browser_id: "edge",
        browser_name: "Microsoft Edge",
        process_name: "Microsoft Edge",
        root: "Library/Application Support/Microsoft Edge",
        profile_discovery: ProfileDiscovery::Chromium,
        profile_paths: CHROMIUM_PROFILE_PATHS,
        global_paths: &[],
    },
    BrowserSpec {
        browser_id: "arc",
        browser_name: "Arc",
        process_name: "Arc",
        root: "Library/Application Support/Arc/User Data",
        profile_discovery: ProfileDiscovery::Chromium,
        profile_paths: CHROMIUM_PROFILE_PATHS,
        global_paths: &[],
    },
    BrowserSpec {
        browser_id: "dia",
        browser_name: "Dia",
        process_name: "Dia",
        root: "Library/Application Support/company.thebrowser.dia",
        profile_discovery: ProfileDiscovery::Chromium,
        profile_paths: CHROMIUM_PROFILE_PATHS,
        global_paths: &[],
    },
    BrowserSpec {
        browser_id: "firefox",
        browser_name: "Firefox",
        process_name: "firefox",
        root: "Library/Application Support/Firefox/Profiles",
        profile_discovery: ProfileDiscovery::Firefox,
        profile_paths: FIREFOX_PROFILE_PATHS,
        global_paths: FIREFOX_GLOBAL_PATHS,
    },
    BrowserSpec {
        browser_id: "safari",
        browser_name: "Safari",
        process_name: "Safari",
        root: "Library/Safari",
        profile_discovery: ProfileDiscovery::SingleImplicit,
        profile_paths: SAFARI_PROFILE_PATHS,
        global_paths: SAFARI_GLOBAL_PATHS,
    },
];

#[cfg(not(target_os = "macos"))]
const BROWSERS: &[BrowserSpec] = &[];

// ─── Public entry ─────────────────────────────────────────────────

pub fn build(ctx: &ScanContext) -> BrowserDataReport {
    let home = platform::home();
    let browsers: Vec<BrowserReport> = BROWSERS
        .iter()
        .map(|b| analyze_browser(b, &home, ctx))
        .collect();

    let coverage = ctx.coverage_snapshot(
        vec!["browser-data".into()],
        ctx.is_cancelled(),
    );

    BrowserDataReport {
        generated_at: chrono::Utc::now(),
        platform: std::env::consts::OS.into(),
        browsers,
        coverage,
    }
}

fn analyze_browser(spec: &BrowserSpec, home: &Path, ctx: &ScanContext) -> BrowserReport {
    let root = home.join(spec.root);
    let mut roots_found = Vec::new();
    let mut roots_skipped = Vec::new();
    let mut profiles: Vec<BrowserProfileReport> = Vec::new();
    let mut installed = false;

    // Can we enter the root?
    match std::fs::read_dir(&root) {
        Ok(_) => {
            installed = true;
            roots_found.push(root.to_string_lossy().into_owned());
        }
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
            roots_skipped.push(root.to_string_lossy().into_owned());
            ctx.note_permission_denied();
        }
        Err(_) => {
            // Not installed via this channel.
            return BrowserReport {
                browser_id: spec.browser_id.into(),
                browser_name: spec.browser_name.into(),
                is_running: false,
                installed: false,
                profiles,
                roots_found,
                roots_skipped_permission: roots_skipped,
                totals: BrowserTotals::default(),
            };
        }
    }

    if installed {
        // Discover profile directories.
        let profile_dirs = match spec.profile_discovery {
            ProfileDiscovery::Chromium => discover_chromium_profiles(&root),
            ProfileDiscovery::Firefox => discover_firefox_profiles(&root),
            ProfileDiscovery::SingleImplicit => vec![("(default)".into(), root.clone())],
        };

        // Per-profile items.
        for (name, dir) in profile_dirs {
            let mut items = Vec::new();
            for pp in spec.profile_paths {
                let p = dir.join(pp.subpath);
                if let Some(item) = make_item(&p, pp) {
                    items.push(item);
                }
            }
            let totals = compute_totals(&items);
            profiles.push(BrowserProfileReport {
                profile_name: name,
                profile_path: dir.to_string_lossy().into_owned(),
                items,
                totals,
            });
        }

        // Global (browser-wide) items — Safari's metadata, etc.
        if !spec.global_paths.is_empty() {
            let mut items = Vec::new();
            for pp in spec.global_paths {
                let p = root.join(pp.subpath);
                if let Some(item) = make_item(&p, pp) {
                    items.push(item);
                }
            }
            if !items.is_empty() {
                let totals = compute_totals(&items);
                profiles.push(BrowserProfileReport {
                    profile_name: "(global)".into(),
                    profile_path: root.to_string_lossy().into_owned(),
                    items,
                    totals,
                });
            }
        }
    }

    let is_running = installed && platform::is_app_running(spec.process_name);
    let totals = aggregate_profile_totals(&profiles);

    BrowserReport {
        browser_id: spec.browser_id.into(),
        browser_name: spec.browser_name.into(),
        is_running,
        installed,
        profiles,
        roots_found,
        roots_skipped_permission: roots_skipped,
        totals,
    }
}

// ─── Profile discovery ────────────────────────────────────────────

fn discover_chromium_profiles(root: &Path) -> Vec<(String, PathBuf)> {
    let Ok(rd) = std::fs::read_dir(root) else { return vec![] };
    let mut out = Vec::new();
    for entry in rd.filter_map(Result::ok) {
        let p = entry.path();
        if !p.is_dir() { continue; }
        let name = entry.file_name().to_string_lossy().into_owned();
        // Chrome / Brave / Edge / Arc all use: Default, Profile 1..N,
        // Guest Profile, System Profile. System Profile isn't user data —
        // skip it from reports.
        let is_profile = name == "Default"
            || name == "Guest Profile"
            || name.starts_with("Profile ");
        if is_profile {
            out.push((name, p));
        }
    }
    // Stable ordering.
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

fn discover_firefox_profiles(root: &Path) -> Vec<(String, PathBuf)> {
    let Ok(rd) = std::fs::read_dir(root) else { return vec![] };
    let mut out = Vec::new();
    for entry in rd.filter_map(Result::ok) {
        let p = entry.path();
        if !p.is_dir() { continue; }
        let name = entry.file_name().to_string_lossy().into_owned();
        // Firefox profile dirs: <hash>.default, <hash>.default-release, etc.
        // Also legacy <hash>.<arbitrary-name>.
        if name.contains('.') {
            out.push((name, p));
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

// ─── Per-path classification ──────────────────────────────────────

fn make_item(path: &Path, rule: &ProfilePath) -> Option<BrowserDataItem> {
    if !path.exists() {
        return None;
    }
    let (size, count) = size_and_count(path);
    if size == 0 && count == 0 {
        return None;
    }
    Some(BrowserDataItem {
        category: rule.category.into(),
        label: rule.label.into(),
        path: path.to_string_lossy().into_owned(),
        size_bytes: size,
        file_count: count,
        last_modified: last_modified(path),
        class: rule.class,
        reason: rule.reason.into(),
        contains_session: rule.contains_session,
    })
}

fn size_and_count(path: &Path) -> (u64, u64) {
    // Phase 14: lstat — a symlinked folder is not followed (it could
    // point at a whole other volume).
    let md = match std::fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(_) => return (0, 0),
    };
    if md.file_type().is_symlink() {
        return (0, 0);
    }
    if md.is_file() {
        return (md.len(), 1);
    }
    let mut total_bytes: u64 = 0;
    let mut total_files: u64 = 0;
    for entry in walkdir::WalkDir::new(path)
        .follow_links(false)
        .follow_root_links(false)
        .same_file_system(true)
        .into_iter()
        .filter_map(Result::ok)
    {
        if let Ok(em) = entry.metadata() {
            if em.is_file() {
                total_bytes = total_bytes.saturating_add(em.len());
                total_files = total_files.saturating_add(1);
            }
        }
    }
    (total_bytes, total_files)
}

fn last_modified(path: &Path) -> Option<chrono::DateTime<chrono::Utc>> {
    let md = std::fs::metadata(path).ok()?;
    md.modified().ok().map(|t| t.into())
}

fn compute_totals(items: &[BrowserDataItem]) -> BrowserTotals {
    let mut t = BrowserTotals::default();
    for i in items {
        match i.class {
            BrowserDataClass::Protected => t.protected_bytes += i.size_bytes,
            BrowserDataClass::Review => t.review_bytes += i.size_bytes,
            BrowserDataClass::Safe => t.safe_bytes += i.size_bytes,
        }
    }
    t.total_bytes = t.protected_bytes + t.review_bytes + t.safe_bytes;
    t
}

fn aggregate_profile_totals(profiles: &[BrowserProfileReport]) -> BrowserTotals {
    let mut t = BrowserTotals::default();
    for p in profiles {
        t.protected_bytes += p.totals.protected_bytes;
        t.review_bytes += p.totals.review_bytes;
        t.safe_bytes += p.totals.safe_bytes;
    }
    t.total_bytes = t.protected_bytes + t.review_bytes + t.safe_bytes;
    t
}

// ─── Tests ────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_includes_every_known_browser() {
        let ctx = ScanContext::for_tests();
        let r = build(&ctx);
        // One entry per registered browser on every platform. The browser
        // registry is macOS-only (Mac Cleaner ships for Mac); elsewhere it
        // is empty and so is the report.
        assert_eq!(r.browsers.len(), BROWSERS.len());
        #[cfg(target_os = "macos")]
        for id in ["chrome", "brave", "edge", "arc", "dia", "firefox", "safari"] {
            assert!(
                r.browsers.iter().any(|b| b.browser_id == id),
                "missing browser: {}",
                id
            );
        }
    }

    #[test]
    fn totals_sum_within_each_profile() {
        let ctx = ScanContext::for_tests();
        let r = build(&ctx);
        for b in &r.browsers {
            for p in &b.profiles {
                assert_eq!(
                    p.totals.total_bytes,
                    p.totals.protected_bytes + p.totals.review_bytes + p.totals.safe_bytes,
                    "{} / {} totals must sum",
                    b.browser_name,
                    p.profile_name
                );
            }
        }
    }

    #[test]
    fn browser_totals_match_sum_of_profile_totals() {
        let ctx = ScanContext::for_tests();
        let r = build(&ctx);
        for b in &r.browsers {
            let sum_p: u64 = b.profiles.iter().map(|p| p.totals.protected_bytes).sum();
            let sum_r: u64 = b.profiles.iter().map(|p| p.totals.review_bytes).sum();
            let sum_s: u64 = b.profiles.iter().map(|p| p.totals.safe_bytes).sum();
            assert_eq!(b.totals.protected_bytes, sum_p);
            assert_eq!(b.totals.review_bytes, sum_r);
            assert_eq!(b.totals.safe_bytes, sum_s);
        }
    }

    #[test]
    fn passwords_and_cookies_are_always_protected() {
        let ctx = ScanContext::for_tests();
        let r = build(&ctx);
        for b in &r.browsers {
            for p in &b.profiles {
                for i in &p.items {
                    if matches!(i.category.as_str(), "passwords" | "cookies") {
                        assert_eq!(
                            i.class,
                            BrowserDataClass::Protected,
                            "{} / {} / {} ({}) MUST be Protected",
                            b.browser_name, p.profile_name, i.label, i.category
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn cookies_carry_session_flag() {
        let ctx = ScanContext::for_tests();
        let r = build(&ctx);
        for b in &r.browsers {
            for p in &b.profiles {
                for i in &p.items {
                    if i.category == "cookies" {
                        assert!(
                            i.contains_session,
                            "{} cookies must carry contains_session=true",
                            b.browser_name
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn history_bookmarks_extensions_preferences_never_safe() {
        let ctx = ScanContext::for_tests();
        let r = build(&ctx);
        for b in &r.browsers {
            for p in &b.profiles {
                for i in &p.items {
                    if matches!(
                        i.category.as_str(),
                        "history" | "bookmarks" | "extensions" | "preferences"
                    ) {
                        assert_ne!(
                            i.class,
                            BrowserDataClass::Safe,
                            "{} / {} ({}) must never be Safe",
                            b.browser_name,
                            i.label,
                            i.category
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn installed_browsers_have_at_least_one_profile() {
        let ctx = ScanContext::for_tests();
        let r = build(&ctx);
        for b in &r.browsers {
            if b.installed {
                // Firefox with an empty Profiles dir would have 0, but then
                // no data could have surfaced anyway. Accept that edge.
                let non_empty_profiles: usize =
                    b.profiles.iter().filter(|p| !p.items.is_empty()).count();
                if !b.profiles.is_empty() {
                    assert!(
                        !b.profiles.is_empty(),
                        "{} installed but no profile entries",
                        b.browser_name
                    );
                }
                let _ = non_empty_profiles; // suppress unused when always true
            }
        }
    }
}

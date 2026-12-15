// Phase 5b: Messaging app analyzer — Telegram, Discord, Slack, Teams, Zoom.
//
// Profile-driven: each app declares its known data roots + per-sub-path
// classification. The analyzer walks the roots, stat()s each sub-path,
// classifies it, and totals by class. Shares the shape of the Phase 5a
// WhatsApp analyzer so the frontend (Phase 11) can render all six apps
// with one component.
//
// Classification rules (identical to WhatsApp policy):
//   PROTECTED — databases, cookies, session state, Local/Session Storage,
//               IndexedDB, Preferences. Deleting = logged out / lost data.
//   REVIEW    — user downloads, recordings, attachments. User content.
//   SAFE      — regenerable browser-engine caches (Cache, Code Cache,
//               GPUCache, blob_storage, Service Worker/CacheStorage).
//
// Conservative default: anything not explicitly listed in a profile's
// classifications table is NOT surfaced at all. We'd rather under-report
// than misclassify.

use crate::models::{
    MessagingAppItem, MessagingAppReport, MessagingDataClass, MessagingReport, MessagingTotals,
};
use crate::platform;
use crate::scanners::ScanContext;
use std::path::{Path, PathBuf};

/// Hand-written rule for one sub-path under a root.
/// `subpath` is relative to the root; if it doesn't exist we just skip.
struct SubPath {
    subpath: &'static str,
    category: &'static str,
    label: &'static str,
    class: MessagingDataClass,
    reason: &'static str,
}

struct DataRoot {
    /// Relative to `$HOME`.
    rel_path: &'static str,
    /// If empty, the root itself is scanned shallowly with a catch-all
    /// Protected classification. If populated, only these sub-paths are
    /// surfaced.
    sub_paths: &'static [SubPath],
}

struct Profile {
    app_id: &'static str,
    app_name: &'static str,
    /// Process name for the running check. Case-insensitive substring.
    process_name: &'static str,
    roots: &'static [DataRoot],
}

// ─── Standard rule-sets reused across Electron-based apps ─────────

#[cfg(target_os = "macos")]
const ELECTRON_STANDARD: &[SubPath] = &[
    // Chromium-engine caches that every Electron app regenerates.
    SubPath {
        subpath: "Cache",
        category: "cache",
        label: "HTTP cache",
        class: MessagingDataClass::Safe,
        reason: "Chromium HTTP cache. Rebuilt automatically.",
    },
    SubPath {
        subpath: "Code Cache",
        category: "cache",
        label: "JS code cache",
        class: MessagingDataClass::Safe,
        reason: "V8 bytecode cache. Rebuilt on next launch.",
    },
    SubPath {
        subpath: "GPUCache",
        category: "cache",
        label: "GPU shader cache",
        class: MessagingDataClass::Safe,
        reason: "GPU shader cache. Rebuilt by the compositor.",
    },
    SubPath {
        subpath: "blob_storage",
        category: "cache",
        label: "Blob storage cache",
        class: MessagingDataClass::Safe,
        reason: "Transient blob storage. Safe to reclaim.",
    },
    SubPath {
        subpath: "Service Worker/CacheStorage",
        category: "cache",
        label: "Service Worker cache",
        class: MessagingDataClass::Safe,
        reason: "Service Worker cache. Rebuilt on use.",
    },
    SubPath {
        subpath: "Crashpad",
        category: "crash-reports",
        label: "Crash reports",
        class: MessagingDataClass::Safe,
        reason: "Local crash report database. Clear anytime.",
    },
    // Session + state — PROTECTED.
    SubPath {
        subpath: "Local Storage",
        category: "session",
        label: "Local Storage (session + auth)",
        class: MessagingDataClass::Protected,
        reason: "Login session, tokens, local preferences. Deleting signs you out.",
    },
    SubPath {
        subpath: "Session Storage",
        category: "session",
        label: "Session Storage",
        class: MessagingDataClass::Protected,
        reason: "In-flight session state. Protected.",
    },
    SubPath {
        subpath: "IndexedDB",
        category: "database",
        label: "IndexedDB (app data)",
        class: MessagingDataClass::Protected,
        reason: "Structured app data (message cache, settings). Protected.",
    },
    SubPath {
        subpath: "Cookies",
        category: "session",
        label: "Cookies",
        class: MessagingDataClass::Protected,
        reason: "Session cookies. Deleting signs you out.",
    },
    SubPath {
        subpath: "Preferences",
        category: "preferences",
        label: "App preferences",
        class: MessagingDataClass::Protected,
        reason: "User preferences — protected.",
    },
];

// ─── Profiles ─────────────────────────────────────────────────────

#[cfg(target_os = "macos")]
const PROFILES: &[Profile] = &[
    Profile {
        app_id: "telegram",
        app_name: "Telegram",
        process_name: "Telegram",
        roots: &[
            // App Store Telegram
            DataRoot {
                rel_path: "Library/Containers/ru.keepcoder.Telegram/Data/Library/Application Support/Telegram",
                sub_paths: &[
                    SubPath {
                        subpath: "account-*/postbox/db",
                        category: "database",
                        label: "Telegram message database",
                        class: MessagingDataClass::Protected,
                        reason: "Message store. Deleting loses chat history.",
                    },
                    SubPath {
                        subpath: "account-*/postbox/media",
                        category: "media",
                        label: "Cached media",
                        class: MessagingDataClass::Review,
                        reason: "Downloaded photos / videos. User content — review before clearing.",
                    },
                ],
            },
            // Standalone Telegram Desktop (direct download, not App Store)
            DataRoot {
                rel_path: "Library/Application Support/Telegram Desktop",
                sub_paths: &[
                    SubPath {
                        subpath: "tdata/user_data",
                        category: "database",
                        label: "Telegram Desktop local data",
                        class: MessagingDataClass::Protected,
                        reason: "Message store + session. Deleting signs you out and loses local history.",
                    },
                    SubPath {
                        subpath: "tdata/user_data/cache",
                        category: "cache",
                        label: "Telegram media cache",
                        class: MessagingDataClass::Safe,
                        reason: "Cached media thumbnails. Re-downloaded on demand.",
                    },
                ],
            },
        ],
    },
    Profile {
        app_id: "discord",
        app_name: "Discord",
        process_name: "Discord",
        roots: &[DataRoot {
            rel_path: "Library/Application Support/discord",
            sub_paths: ELECTRON_STANDARD,
        }],
    },
    Profile {
        app_id: "slack",
        app_name: "Slack",
        process_name: "Slack",
        roots: &[
            // App Store Slack
            DataRoot {
                rel_path: "Library/Containers/com.tinyspeck.slackmacgap/Data/Library/Application Support/Slack",
                sub_paths: ELECTRON_STANDARD,
            },
            // Standalone download
            DataRoot {
                rel_path: "Library/Application Support/Slack",
                sub_paths: ELECTRON_STANDARD,
            },
        ],
    },
    Profile {
        app_id: "teams",
        app_name: "Microsoft Teams",
        process_name: "Microsoft Teams",
        roots: &[
            // "Classic" Teams
            DataRoot {
                rel_path: "Library/Application Support/Microsoft/Teams",
                sub_paths: &[
                    SubPath {
                        subpath: "Cache",
                        category: "cache",
                        label: "Teams HTTP cache",
                        class: MessagingDataClass::Safe,
                        reason: "Chromium HTTP cache. Rebuilt automatically.",
                    },
                    SubPath {
                        subpath: "GPUCache",
                        category: "cache",
                        label: "GPU shader cache",
                        class: MessagingDataClass::Safe,
                        reason: "Rebuilt by the compositor.",
                    },
                    SubPath {
                        subpath: "Code Cache",
                        category: "cache",
                        label: "JS code cache",
                        class: MessagingDataClass::Safe,
                        reason: "V8 bytecode cache.",
                    },
                    SubPath {
                        subpath: "blob_storage",
                        category: "cache",
                        label: "Blob storage cache",
                        class: MessagingDataClass::Safe,
                        reason: "Transient blob storage.",
                    },
                    SubPath {
                        subpath: "IndexedDB",
                        category: "database",
                        label: "IndexedDB",
                        class: MessagingDataClass::Protected,
                        reason: "Local message + state store. Protected.",
                    },
                    SubPath {
                        subpath: "Local Storage",
                        category: "session",
                        label: "Local Storage (session)",
                        class: MessagingDataClass::Protected,
                        reason: "Login session. Deleting signs you out.",
                    },
                    SubPath {
                        subpath: "Cookies",
                        category: "session",
                        label: "Cookies",
                        class: MessagingDataClass::Protected,
                        reason: "Session cookies.",
                    },
                ],
            },
            // New Teams (MSFT 2024 rewrite — WebView2, lives in Group Containers)
            DataRoot {
                rel_path: "Library/Group Containers/UBF8T346G9.com.microsoft.teams",
                sub_paths: &[
                    SubPath {
                        subpath: "EBWebView/Default/Cache",
                        category: "cache",
                        label: "WebView cache",
                        class: MessagingDataClass::Safe,
                        reason: "WebView2 HTTP cache.",
                    },
                    SubPath {
                        subpath: "EBWebView/Default/GPUCache",
                        category: "cache",
                        label: "GPU shader cache",
                        class: MessagingDataClass::Safe,
                        reason: "Rebuilt on launch.",
                    },
                    SubPath {
                        subpath: "EBWebView/Default/Code Cache",
                        category: "cache",
                        label: "JS code cache",
                        class: MessagingDataClass::Safe,
                        reason: "V8 bytecode cache.",
                    },
                ],
            },
        ],
    },
    Profile {
        app_id: "zoom",
        app_name: "Zoom",
        process_name: "zoom.us",
        roots: &[DataRoot {
            rel_path: "Library/Application Support/zoom.us",
            sub_paths: &[
                SubPath {
                    subpath: "data/VirtualBkgnd_Custom",
                    category: "media",
                    label: "Custom virtual backgrounds",
                    class: MessagingDataClass::Review,
                    reason: "Your custom virtual background images. Review before clearing.",
                },
                SubPath {
                    subpath: "data/VirtualBkgnd_Default",
                    category: "cache",
                    label: "Default virtual backgrounds",
                    class: MessagingDataClass::Safe,
                    reason: "Zoom-shipped defaults. Re-downloaded on demand.",
                },
                SubPath {
                    subpath: "AutoUpdater",
                    category: "cache",
                    label: "AutoUpdater files",
                    class: MessagingDataClass::Safe,
                    reason: "Zoom's auto-updater staging area.",
                },
                SubPath {
                    subpath: "logs",
                    category: "logs",
                    label: "Zoom logs",
                    class: MessagingDataClass::Safe,
                    reason: "Diagnostic logs — clear anytime.",
                },
            ],
        }],
    },
];

#[cfg(not(target_os = "macos"))]
const PROFILES: &[Profile] = &[];

// ─── Public entry ─────────────────────────────────────────────────

pub fn build(ctx: &ScanContext) -> MessagingReport {
    let home = platform::home();
    let apps: Vec<MessagingAppReport> = PROFILES
        .iter()
        .map(|p| analyze_profile(p, &home, ctx))
        .collect();

    let coverage = ctx.coverage_snapshot(
        vec!["messaging-apps".into()],
        ctx.is_cancelled(),
    );

    MessagingReport {
        generated_at: chrono::Utc::now(),
        platform: std::env::consts::OS.into(),
        apps,
        coverage,
    }
}

fn analyze_profile(p: &Profile, home: &Path, ctx: &ScanContext) -> MessagingAppReport {
    let mut items = Vec::new();
    let mut roots_found = Vec::new();
    let mut roots_skipped = Vec::new();
    let mut installed = false;

    for root in p.roots {
        let full = home.join(root.rel_path);
        match std::fs::read_dir(&full) {
            Ok(_) => {
                installed = true;
                roots_found.push(full.to_string_lossy().into_owned());
            }
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
                roots_skipped.push(full.to_string_lossy().into_owned());
                ctx.note_permission_denied();
                continue;
            }
            Err(_) => continue, // doesn't exist — app not installed via this channel
        }

        for sp in root.sub_paths {
            let candidates = expand_glob(&full, sp.subpath);
            for cand in candidates {
                if !cand.exists() {
                    continue;
                }
                let (size, count) = size_and_count(&cand);
                if size == 0 && count == 0 {
                    continue;
                }
                items.push(MessagingAppItem {
                    category: sp.category.into(),
                    label: sp.label.into(),
                    path: cand.to_string_lossy().into_owned(),
                    size_bytes: size,
                    file_count: count,
                    last_modified: last_modified(&cand),
                    class: sp.class,
                    reason: sp.reason.into(),
                });
            }
        }
    }

    let totals = compute_totals(&items);
    let is_running = installed && platform::is_app_running(p.process_name);

    MessagingAppReport {
        app_id: p.app_id.into(),
        app_name: p.app_name.into(),
        is_running,
        installed,
        roots_found,
        roots_skipped_permission: roots_skipped,
        items,
        totals,
    }
}

// ─── Helpers ──────────────────────────────────────────────────────

/// Minimal glob support. We only handle the Telegram "account-*" pattern
/// — one `*` segment anywhere in the path. Everything else is treated
/// literally. Avoids pulling in the full `glob` crate for a single use.
fn expand_glob(root: &Path, subpath: &str) -> Vec<PathBuf> {
    if !subpath.contains('*') {
        return vec![root.join(subpath)];
    }
    let parts: Vec<&str> = subpath.split('/').collect();
    let mut frontier: Vec<PathBuf> = vec![root.to_path_buf()];
    for part in parts {
        let mut next = Vec::new();
        for base in &frontier {
            if part == "*" {
                if let Ok(rd) = std::fs::read_dir(base) {
                    for e in rd.filter_map(Result::ok) {
                        next.push(e.path());
                    }
                }
            } else if part.contains('*') {
                let (prefix, suffix) = split_once(part, '*');
                if let Ok(rd) = std::fs::read_dir(base) {
                    for e in rd.filter_map(Result::ok) {
                        let name = e.file_name().to_string_lossy().into_owned();
                        if name.starts_with(prefix) && name.ends_with(suffix) {
                            next.push(e.path());
                        }
                    }
                }
            } else {
                // Literal segment — only keep if the joined path still exists.
                // Without this, "account-*/postbox/db" would return three
                // paths for a tree that only has two accounts with a db dir.
                let joined = base.join(part);
                if joined.exists() {
                    next.push(joined);
                }
            }
        }
        frontier = next;
        if frontier.is_empty() {
            return vec![];
        }
    }
    frontier
}

fn split_once(s: &str, sep: char) -> (&str, &str) {
    match s.find(sep) {
        Some(i) => (&s[..i], &s[i + sep.len_utf8()..]),
        None => (s, ""),
    }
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

fn compute_totals(items: &[MessagingAppItem]) -> MessagingTotals {
    let mut t = MessagingTotals::default();
    for i in items {
        match i.class {
            MessagingDataClass::Protected => t.protected_bytes += i.size_bytes,
            MessagingDataClass::Review => t.review_bytes += i.size_bytes,
            MessagingDataClass::Safe => t.safe_bytes += i.size_bytes,
        }
    }
    t.total_bytes = t.protected_bytes + t.review_bytes + t.safe_bytes;
    t
}

// ─── Tests ────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_returns_all_profiles() {
        let ctx = ScanContext::for_tests();
        let r = build(&ctx);
        // The profile registry is macOS-only; elsewhere it is empty.
        #[cfg(target_os = "macos")]
        for id in ["telegram", "discord", "slack", "teams", "zoom"] {
            assert!(r.apps.iter().any(|a| a.app_id == id), "missing app: {}", id);
        }
        assert_eq!(
            r.apps.len(),
            PROFILES.len(),
            "every profile must produce an entry"
        );
    }

    #[test]
    fn totals_sum_consistently() {
        let ctx = ScanContext::for_tests();
        let r = build(&ctx);
        for app in &r.apps {
            assert_eq!(
                app.totals.total_bytes,
                app.totals.protected_bytes + app.totals.review_bytes + app.totals.safe_bytes,
                "{} totals must sum",
                app.app_name
            );
        }
    }

    #[test]
    fn database_and_session_items_are_never_safe() {
        let ctx = ScanContext::for_tests();
        let r = build(&ctx);
        for app in &r.apps {
            for i in &app.items {
                if matches!(i.category.as_str(), "database" | "session" | "preferences") {
                    assert_ne!(
                        i.class,
                        MessagingDataClass::Safe,
                        "{} / {} ({}) must not be Safe",
                        app.app_name,
                        i.label,
                        i.category
                    );
                }
            }
        }
    }

    #[test]
    fn roots_found_and_skipped_are_disjoint() {
        let ctx = ScanContext::for_tests();
        let r = build(&ctx);
        for app in &r.apps {
            for f in &app.roots_found {
                assert!(!app.roots_skipped_permission.contains(f));
            }
        }
    }

    #[test]
    fn installed_flag_implies_a_root_was_found() {
        let ctx = ScanContext::for_tests();
        let r = build(&ctx);
        for app in &r.apps {
            if app.installed {
                assert!(
                    !app.roots_found.is_empty(),
                    "{} marked installed but no roots found",
                    app.app_name
                );
            }
        }
    }

    #[test]
    fn expand_glob_handles_star() {
        use std::fs;
        let dir = std::env::temp_dir().join(format!("mc-glob-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(dir.join("account-1/postbox/db")).unwrap();
        fs::create_dir_all(dir.join("account-2/postbox/db")).unwrap();
        fs::create_dir_all(dir.join("account-X/other")).unwrap();
        let hits = expand_glob(&dir, "account-*/postbox/db");
        assert_eq!(hits.len(), 2);
        fs::remove_dir_all(&dir).ok();
    }
}

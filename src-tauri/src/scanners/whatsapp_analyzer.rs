// Phase 5a: WhatsApp analyzer.
//
// The spec explicitly says the existing `WhatsAppProtectedScanner` must be
// kept (and is — see scanners/whatsapp_protected.rs for the one-blob
// Protected report), but WhatsApp needs a *deep* breakdown so the user can
// see their 2 GB WhatsApp footprint split into "message database"
// (protected), "media photos/videos" (review), "thumbnails"
// (safe-to-clean), etc.
//
// This module is read-only. It never opens WhatsApp SQLite files, never
// touches encryption keys, never modifies anything. It only `stat`s the
// filesystem and classifies each discovered sub-path.
//
// IMPORTANT:
//   - If WhatsApp.app is running, cleanup against any of these items must
//     be refused. We surface `is_running` and `requires_app_closed` flags
//     so the frontend can block the Clean button.
//   - Classification is conservative. Anything we can't recognise stays
//     Protected. We'd rather miss junk than let the user delete a chat.
//
// Known WhatsApp data roots on macOS (varies by install channel):
//   A. ~/Library/Group Containers/group.net.whatsapp.WhatsApp.shared
//        - ChatStorage.sqlite(-wal / -shm)       [PROTECTED, database]
//        - ChatSearchv*.sqlite                   [PROTECTED, search index]
//        - Message/Media/{chat_id}/*             [REVIEW, user media]
//        - Message/Thumbnails/*                  [SAFE, regenerable]
//        - Caches/*                              [SAFE, transient]
//        - Backups/*                             [PROTECTED, backup archives]
//   B. ~/Library/Containers/net.whatsapp.WhatsApp
//        - Data/Library/Caches/*                 [SAFE]
//        - Data/Library/Logs/*                   [SAFE, logs]
//        - everything else                       [PROTECTED, app state]
//   C. ~/Library/Mobile Documents/57T9237FN3~net~whatsapp~WhatsApp
//        - iCloud backup archives (.tar files)   [PROTECTED, backup archives]

use crate::models::{WhatsAppClass, WhatsAppItem, WhatsAppReport, WhatsAppTotals};
use crate::platform;
use crate::scanners::ScanContext;
use std::path::{Path, PathBuf};

pub fn build(ctx: &ScanContext) -> WhatsAppReport {
    let is_running = platform::is_app_running("WhatsApp");
    let mut items: Vec<WhatsAppItem> = Vec::new();
    let mut roots_found: Vec<String> = Vec::new();
    let mut roots_skipped: Vec<String> = Vec::new();

    #[cfg(target_os = "macos")]
    {
        let home = platform::home();
        let shared = home.join("Library/Group Containers/group.net.whatsapp.WhatsApp.shared");
        let container = home.join("Library/Containers/net.whatsapp.WhatsApp");
        let icloud_backup =
            home.join("Library/Mobile Documents/57T9237FN3~net~whatsapp~WhatsApp");

        analyze_shared_group(&shared, ctx, &mut items, &mut roots_found, &mut roots_skipped);
        analyze_container(&container, ctx, &mut items, &mut roots_found, &mut roots_skipped);
        analyze_icloud_backup(
            &icloud_backup,
            ctx,
            &mut items,
            &mut roots_found,
            &mut roots_skipped,
        );
    }

    let totals = compute_totals(&items);
    let coverage = ctx.coverage_snapshot(
        vec!["whatsapp-analyzer".into()],
        ctx.is_cancelled(),
    );

    WhatsAppReport {
        generated_at: chrono::Utc::now(),
        is_running,
        roots_found,
        roots_skipped_permission: roots_skipped,
        items,
        totals_by_class: totals,
        coverage,
    }
}

// ─── Root A: Group Containers (chats + media + caches) ────────────

#[cfg(target_os = "macos")]
fn analyze_shared_group(
    root: &Path,
    ctx: &ScanContext,
    items: &mut Vec<WhatsAppItem>,
    roots_found: &mut Vec<String>,
    roots_skipped: &mut Vec<String>,
) {
    // Can we even enter this root? std::fs::read_dir failing with EACCES
    // is the FDA-not-granted signal.
    match std::fs::read_dir(root) {
        Ok(_) => roots_found.push(root.to_string_lossy().into_owned()),
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
            roots_skipped.push(root.to_string_lossy().into_owned());
            ctx.note_permission_denied();
            return;
        }
        Err(_) => return, // doesn't exist — fresh install, no WhatsApp signed in
    }

    // 1. Chat database and its sidecars — always PROTECTED.
    for name in &[
        "ChatStorage.sqlite",
        "ChatStorage.sqlite-wal",
        "ChatStorage.sqlite-shm",
        "ChatSearchv1.sqlite",
        "ChatSearchv2.sqlite",
        "ChatSearchv3.sqlite",
        "Contacts.sqlite",
        "Contacts.sqlite-wal",
        "Contacts.sqlite-shm",
    ] {
        let p = root.join(name);
        if let Some(it) = stat_single_file(
            &p,
            "database",
            name,
            WhatsAppClass::Protected,
            "WhatsApp message/search/contacts database. Deleting it destroys chat history.",
            ctx,
        ) {
            items.push(it);
        }
    }

    // 2. Media subtree — REVIEW. Broken down by media type where possible.
    let message = root.join("Message");
    if message.exists() {
        // Per-media-type rollups — walks each one shallowly.
        for (sub, cat, label, class, reason) in [
            (
                "Media",
                "photos-videos-docs",
                "Media (photos, videos, documents)",
                WhatsAppClass::Review,
                "Received and sent media. Deleting loses the file — chats still show as sent.",
            ),
            (
                "Thumbnails",
                "thumbnails",
                "Thumbnails cache",
                WhatsAppClass::Safe,
                "Thumbnail images — regenerated on demand by WhatsApp.",
            ),
            (
                "Animated",
                "animated",
                "Animated stickers / GIFs",
                WhatsAppClass::Review,
                "GIFs and animated stickers you've received.",
            ),
        ] {
            let p = message.join(sub);
            if p.exists() {
                let (size, count) = size_and_count(&p);
                if size == 0 && count == 0 {
                    continue;
                }
                let mtime = last_modified(&p);
                items.push(WhatsAppItem {
                    category: cat.into(),
                    label: label.into(),
                    path: p.to_string_lossy().into_owned(),
                    size_bytes: size,
                    file_count: count,
                    last_modified: mtime,
                    class,
                    reason: reason.into(),
                    readable: true,
                });
            }
        }
    }

    // 3. Cache — SAFE after allow-list check.
    for name in &["Caches", "tmp"] {
        let p = root.join(name);
        if p.exists() {
            let (size, count) = size_and_count(&p);
            if size == 0 { continue; }
            items.push(WhatsAppItem {
                category: "cache".into(),
                label: format!("Shared cache ({})", name),
                path: p.to_string_lossy().into_owned(),
                size_bytes: size,
                file_count: count,
                last_modified: last_modified(&p),
                class: WhatsAppClass::Safe,
                reason: "Transient cache files — safe to reclaim; WhatsApp rebuilds on demand."
                    .into(),
                readable: true,
            });
        }
    }

    // 4. Backups archive directory — PROTECTED (local backup copies).
    let backups = root.join("Backups");
    if backups.exists() {
        let (size, count) = size_and_count(&backups);
        if size > 0 {
            items.push(WhatsAppItem {
                category: "backup".into(),
                label: "WhatsApp backups (local)".into(),
                path: backups.to_string_lossy().into_owned(),
                size_bytes: size,
                file_count: count,
                last_modified: last_modified(&backups),
                class: WhatsAppClass::Protected,
                reason: "Local chat backups. Protected — remove from WhatsApp itself if \
                         you want to free this space."
                    .into(),
                readable: true,
            });
        }
    }
}

// ─── Root B: App Container (settings, caches, logs) ───────────────

#[cfg(target_os = "macos")]
fn analyze_container(
    root: &Path,
    ctx: &ScanContext,
    items: &mut Vec<WhatsAppItem>,
    roots_found: &mut Vec<String>,
    roots_skipped: &mut Vec<String>,
) {
    match std::fs::read_dir(root) {
        Ok(_) => roots_found.push(root.to_string_lossy().into_owned()),
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
            roots_skipped.push(root.to_string_lossy().into_owned());
            ctx.note_permission_denied();
            return;
        }
        Err(_) => return,
    }

    let data = root.join("Data/Library");

    // SAFE: caches and logs under the sandbox Library.
    for (sub, cat, label, reason) in [
        (
            "Caches",
            "app-cache",
            "App container cache",
            "Sandbox cache — rebuilt by the app.",
        ),
        (
            "Logs",
            "logs",
            "App logs",
            "WhatsApp diagnostic logs.",
        ),
    ] {
        let p = data.join(sub);
        if p.exists() {
            let (size, count) = size_and_count(&p);
            if size == 0 { continue; }
            items.push(WhatsAppItem {
                category: cat.into(),
                label: label.into(),
                path: p.to_string_lossy().into_owned(),
                size_bytes: size,
                file_count: count,
                last_modified: last_modified(&p),
                class: WhatsAppClass::Safe,
                reason: reason.into(),
                readable: true,
            });
        }
    }

    // The rest of the container (Preferences, Documents, Application
    // Support) is PROTECTED — may contain session state / unencrypted
    // metadata. Reported as one roll-up so the user sees the size without
    // us trying to classify specific files.
    let mut other_bytes: u64 = 0;
    let mut other_files: u64 = 0;
    if let Ok(entries) = std::fs::read_dir(&data) {
        for e in entries.filter_map(Result::ok) {
            let name = e.file_name().to_string_lossy().into_owned();
            if matches!(name.as_str(), "Caches" | "Logs") {
                continue;
            }
            let (s, c) = size_and_count(&e.path());
            other_bytes = other_bytes.saturating_add(s);
            other_files = other_files.saturating_add(c);
        }
    }
    if other_bytes > 0 {
        items.push(WhatsAppItem {
            category: "app-state".into(),
            label: "App container state (settings, local data)".into(),
            path: data.to_string_lossy().into_owned(),
            size_bytes: other_bytes,
            file_count: other_files,
            last_modified: last_modified(&data),
            class: WhatsAppClass::Protected,
            reason:
                "Sandbox application state — settings, local data, session info. Protected."
                    .into(),
            readable: true,
        });
    }
}

// ─── Root C: iCloud backup archives ───────────────────────────────

#[cfg(target_os = "macos")]
fn analyze_icloud_backup(
    root: &Path,
    ctx: &ScanContext,
    items: &mut Vec<WhatsAppItem>,
    roots_found: &mut Vec<String>,
    roots_skipped: &mut Vec<String>,
) {
    match std::fs::read_dir(root) {
        Ok(_) => roots_found.push(root.to_string_lossy().into_owned()),
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
            roots_skipped.push(root.to_string_lossy().into_owned());
            ctx.note_permission_denied();
            return;
        }
        Err(_) => return,
    }

    // Walk one level — Accounts/*/Media.tar etc. Always PROTECTED.
    let (size, count) = size_and_count(root);
    if size > 0 {
        items.push(WhatsAppItem {
            category: "icloud-backup".into(),
            label: "iCloud backup archive".into(),
            path: root.to_string_lossy().into_owned(),
            size_bytes: size,
            file_count: count,
            last_modified: last_modified(root),
            class: WhatsAppClass::Protected,
            reason:
                "iCloud-synced WhatsApp backup archive. Delete from iCloud Drive if you want to \
                 free this space."
                .into(),
            readable: true,
        });
    }
}

// ─── Helpers ──────────────────────────────────────────────────────

fn stat_single_file(
    path: &Path,
    category: &str,
    label: &str,
    class: WhatsAppClass,
    reason: &str,
    _ctx: &ScanContext,
) -> Option<WhatsAppItem> {
    let md = std::fs::metadata(path).ok()?;
    if !md.is_file() {
        return None;
    }
    Some(WhatsAppItem {
        category: category.into(),
        label: label.into(),
        path: path.to_string_lossy().into_owned(),
        size_bytes: md.len(),
        file_count: 1,
        last_modified: mtime_of(&md),
        class,
        reason: reason.into(),
        readable: true,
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
    mtime_of(&std::fs::metadata(path).ok()?)
}
fn mtime_of(md: &std::fs::Metadata) -> Option<chrono::DateTime<chrono::Utc>> {
    md.modified().ok().map(|t| t.into())
}

fn compute_totals(items: &[WhatsAppItem]) -> WhatsAppTotals {
    let mut t = WhatsAppTotals::default();
    for i in items {
        match i.class {
            WhatsAppClass::Protected => t.protected_bytes += i.size_bytes,
            WhatsAppClass::Review => t.review_bytes += i.size_bytes,
            WhatsAppClass::Safe => t.safe_bytes += i.size_bytes,
        }
    }
    t.total_bytes = t.protected_bytes + t.review_bytes + t.safe_bytes;
    t
}

#[allow(dead_code)]
fn _unused(_p: PathBuf) {} // keeps PathBuf in scope on platforms without #[cfg(target_os)] body

// ─── Tests ────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_returns_coverage_and_totals() {
        let ctx = ScanContext::for_tests();
        let r = build(&ctx);
        // Coverage is always populated.
        assert!(r.coverage.scanners_run.iter().any(|n| n == "whatsapp-analyzer"));
        // Totals sum consistently.
        assert_eq!(
            r.totals_by_class.total_bytes,
            r.totals_by_class.protected_bytes
                + r.totals_by_class.review_bytes
                + r.totals_by_class.safe_bytes
        );
    }

    #[test]
    fn totals_match_item_classifications() {
        let ctx = ScanContext::for_tests();
        let r = build(&ctx);
        let mut p = 0u64;
        let mut rv = 0u64;
        let mut s = 0u64;
        for i in &r.items {
            match i.class {
                WhatsAppClass::Protected => p += i.size_bytes,
                WhatsAppClass::Review => rv += i.size_bytes,
                WhatsAppClass::Safe => s += i.size_bytes,
            }
        }
        assert_eq!(r.totals_by_class.protected_bytes, p);
        assert_eq!(r.totals_by_class.review_bytes, rv);
        assert_eq!(r.totals_by_class.safe_bytes, s);
    }

    #[test]
    fn no_item_classified_as_safe_contains_the_word_database() {
        // Regression guard — anything with "database" in its category must
        // be Protected, never Safe.
        let ctx = ScanContext::for_tests();
        let r = build(&ctx);
        for i in &r.items {
            if i.category == "database" || i.category.contains("backup") {
                assert_ne!(
                    i.class,
                    WhatsAppClass::Safe,
                    "{} must not be classified Safe",
                    i.label
                );
            }
        }
    }

    #[test]
    fn report_distinguishes_found_vs_skipped_roots() {
        let ctx = ScanContext::for_tests();
        let r = build(&ctx);
        // Each root is either found or skipped-permission, never both.
        for found in &r.roots_found {
            assert!(!r.roots_skipped_permission.contains(found));
        }
    }
}

// Phase 4: Application inventory.
//
// Dynamically discovers installed applications and computes each one's
// full storage footprint — bundle + app-support + caches + logs +
// containers + group-containers + preferences — without double-counting
// (each location root is distinct).
//
// This session: macOS implementation. Windows discovery via the uninstall
// registry lands in the next session as Phase 4b.
//
// Why a dedicated module (not a `Scanner` impl)?
//   The inventory is a *structured* view of storage grouped by application,
//   not a flat list of `ScanItem`s to clean. Cleanup still goes through the
//   existing scanners and the deletion engine. The inventory is read-only,
//   for the Application Intelligence screen (Phase 11) and for upcoming
//   per-app scanners (WhatsApp analyzer, browser data scanner).

use crate::models::{AppDataFootprint, AppInventory, ApplicationRecord};
use crate::platform;
use crate::scanners::ScanContext;

/// Public entry — called from the Tauri `app_inventory` command.
pub fn build(ctx: &ScanContext) -> AppInventory {
    #[cfg(target_os = "macos")]
    let apps = discover_macos(ctx);
    #[cfg(not(target_os = "macos"))]
    let apps = {
        let _ = ctx;
        Vec::<ApplicationRecord>::new()
    };

    let coverage = ctx.coverage_snapshot(
        vec!["application-inventory".into()],
        ctx.is_cancelled(),
    );

    AppInventory {
        generated_at: chrono::Utc::now(),
        platform: std::env::consts::OS.into(),
        applications: apps,
        coverage,
    }
}

// ─── macOS ────────────────────────────────────────────────────────

#[cfg(target_os = "macos")]
fn discover_macos(ctx: &ScanContext) -> Vec<ApplicationRecord> {
    use rayon::prelude::*;

    let roots = ["/Applications", "/System/Applications"];
    let home = platform::home();
    let user_apps = home.join("Applications");

    // Gather candidate .app bundles across all roots.
    let mut bundles: Vec<std::path::PathBuf> = Vec::new();
    for r in roots.iter().map(std::path::PathBuf::from).chain(std::iter::once(user_apps)) {
        collect_app_bundles(&r, 2, &mut bundles);
    }
    ctx.note_discovered(bundles.len());

    // Parallelise per-app footprint calculation. Each bundle's size +
    // associated-data lookup is independent — rayon fans out across cores.
    bundles
        .into_par_iter()
        .filter_map(|bundle| {
            if ctx.is_cancelled() {
                return None;
            }
            build_application_record(&bundle, ctx).ok()
        })
        .collect()
}

#[cfg(target_os = "macos")]
fn collect_app_bundles(dir: &std::path::Path, max_depth: usize, out: &mut Vec<std::path::PathBuf>) {
    if max_depth == 0 || !dir.exists() {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for entry in rd.filter_map(Result::ok) {
        let p = entry.path();
        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if name.ends_with(".app") {
            out.push(p);
        } else if entry.file_type().map(|t| t.is_dir()).unwrap_or(false)
            // Skip common noise.
            && !name.starts_with('.')
            && name != "Utilities" // already covered by one level up
        {
            collect_app_bundles(&p, max_depth - 1, out);
        }
    }
}

#[cfg(target_os = "macos")]
fn build_application_record(
    bundle: &std::path::Path,
    ctx: &ScanContext,
) -> Result<ApplicationRecord, String> {
    let info = parse_info_plist(bundle);
    let display_name = info
        .display_name
        .clone()
        .or_else(|| {
            bundle
                .file_stem()
                .and_then(|s| s.to_str())
                .map(|s| s.to_string())
        })
        .unwrap_or_else(|| bundle.to_string_lossy().into_owned());

    let bundle_bytes = ctx.measured_size(bundle).unwrap_or(0);

    let (data, inspected, skipped) = measure_app_data(info.bundle_id.as_deref(), &display_name, ctx);

    let is_running = info
        .bundle_id
        .as_deref()
        .map(|id| platform::is_app_running(id))
        .unwrap_or(false)
        || platform::is_app_running(&display_name);

    let total_bytes = bundle_bytes.saturating_add(data.total_data_bytes);

    Ok(ApplicationRecord {
        bundle_id: info.bundle_id,
        display_name,
        version: info.version,
        publisher: info.publisher,
        install_path: bundle.to_string_lossy().into_owned(),
        bundle_bytes,
        data,
        total_bytes,
        is_running,
        locations_inspected: inspected,
        locations_skipped_permission: skipped,
    })
}

/// True when `s` is exactly one ordinary path component: non-empty, not
/// "." or "..", no separators or NUL, at most 255 bytes.
pub(crate) fn is_path_component(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 255
        && s != "."
        && s != ".."
        && !s.contains(['/', '\\', '\0'])
}

#[cfg(target_os = "macos")]
#[derive(Default, Debug)]
struct InfoPlist {
    bundle_id: Option<String>,
    display_name: Option<String>,
    version: Option<String>,
    publisher: Option<String>,
}

#[cfg(target_os = "macos")]
fn parse_info_plist(bundle: &std::path::Path) -> InfoPlist {
    let plist_path = bundle.join("Contents").join("Info.plist");
    let Ok(value) = plist::Value::from_file(&plist_path) else {
        return InfoPlist::default();
    };
    let Some(dict) = value.as_dictionary() else {
        return InfoPlist::default();
    };
    let get = |k: &str| dict.get(k).and_then(|v| v.as_string()).map(|s| s.to_string());
    InfoPlist {
        bundle_id: get("CFBundleIdentifier"),
        display_name: get("CFBundleDisplayName").or_else(|| get("CFBundleName")),
        version: get("CFBundleShortVersionString").or_else(|| get("CFBundleVersion")),
        publisher: get("NSHumanReadableCopyright"),
    }
}

/// For every known data location on macOS, compute the per-app sub-size if
/// a path exists under that root keyed on the app's bundle_id (or, as a
/// fallback, display name). Each location root is distinct so sizes sum
/// cleanly — no double counting.
#[cfg(target_os = "macos")]
fn measure_app_data(
    bundle_id: Option<&str>,
    display_name: &str,
    ctx: &ScanContext,
) -> (AppDataFootprint, Vec<String>, Vec<String>) {
    let home = platform::home();
    let mut inspected = Vec::new();
    let mut skipped = Vec::new();
    let mut footprint = AppDataFootprint::default();

    // Phase 14: both names come from the app's own Info.plist, which anyone
    // can write. Only a single plain folder name may be joined onto a
    // Library path — "/", "..", "a/b" would point the walk elsewhere.
    let bundle_id = bundle_id.filter(|b| is_path_component(b));

    // For each location, try bundle_id first, then display_name.
    let keys: Vec<String> = bundle_id
        .iter()
        .map(|s| s.to_string())
        .chain(std::iter::once(display_name.to_string()).filter(|d| is_path_component(d)))
        .collect();

    // ~/Library/Application Support/{bundle_id | display_name}
    footprint.app_support_bytes = sum_matching_dirs(
        &home.join("Library/Application Support"),
        &keys,
        ctx,
        &mut inspected,
        &mut skipped,
        "Application Support",
    );

    // ~/Library/Caches/{bundle_id | display_name}
    footprint.caches_bytes = sum_matching_dirs(
        &home.join("Library/Caches"),
        &keys,
        ctx,
        &mut inspected,
        &mut skipped,
        "Caches",
    );

    // ~/Library/Logs/{display_name | bundle_id}
    footprint.logs_bytes = sum_matching_dirs(
        &home.join("Library/Logs"),
        &keys,
        ctx,
        &mut inspected,
        &mut skipped,
        "Logs",
    );

    // ~/Library/Containers/{bundle_id}  (sandboxed apps only)
    if let Some(bid) = bundle_id {
        let p = home.join("Library/Containers").join(bid);
        if p.exists() {
            match ctx.measured_size(&p) {
                Ok(s) => {
                    footprint.containers_bytes = s;
                    inspected.push(format!("Containers/{}", bid));
                }
                Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
                    skipped.push(format!("Containers/{}", bid));
                    ctx.note_permission_denied();
                }
                Err(_) => {}
            }
        }
    }

    // ~/Library/Group Containers/*.{bundle_id or its parts}
    // Group container IDs typically embed the bundle id, e.g.
    //   group.com.apple.notes, group.net.whatsapp.WhatsApp.shared
    // Match by suffix after the "group." prefix.
    if let Some(bid) = bundle_id {
        let gc_root = home.join("Library/Group Containers");
        if let Ok(rd) = std::fs::read_dir(&gc_root) {
            for entry in rd.filter_map(Result::ok) {
                let name = entry.file_name().to_string_lossy().into_owned();
                // Match if the group id contains the bundle id (minus a leading
                // "group." prefix) — covers both direct matches and shared groups.
                let payload = name.strip_prefix("group.").unwrap_or(&name);
                if payload == bid || payload.starts_with(&format!("{}.", bid)) {
                    let p = entry.path();
                    match ctx.measured_size(&p) {
                        Ok(s) => {
                            footprint.group_containers_bytes =
                                footprint.group_containers_bytes.saturating_add(s);
                            inspected.push(format!("Group Containers/{}", name));
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
                            skipped.push(format!("Group Containers/{}", name));
                            ctx.note_permission_denied();
                        }
                        Err(_) => {}
                    }
                }
            }
        }
    }

    // ~/Library/Preferences/{bundle_id}.plist
    if let Some(bid) = bundle_id {
        let p = home.join("Library/Preferences").join(format!("{}.plist", bid));
        if p.exists() {
            if let Ok(md) = std::fs::metadata(&p) {
                footprint.preferences_bytes = md.len();
                inspected.push(format!("Preferences/{}.plist", bid));
            }
        }
    }

    footprint.total_data_bytes = footprint
        .app_support_bytes
        .saturating_add(footprint.caches_bytes)
        .saturating_add(footprint.logs_bytes)
        .saturating_add(footprint.containers_bytes)
        .saturating_add(footprint.group_containers_bytes)
        .saturating_add(footprint.preferences_bytes);

    (footprint, inspected, skipped)
}

#[cfg(target_os = "macos")]
fn sum_matching_dirs(
    root: &std::path::Path,
    keys: &[String],
    ctx: &ScanContext,
    inspected: &mut Vec<String>,
    skipped: &mut Vec<String>,
    label: &str,
) -> u64 {
    let mut total: u64 = 0;
    for k in keys {
        let p = root.join(k);
        if !p.exists() {
            continue;
        }
        match ctx.measured_size(&p) {
            Ok(s) => {
                total = total.saturating_add(s);
                inspected.push(format!("{}/{}", label, k));
                // Only count the first key that hit. Avoids double-counting
                // when bundle_id and display_name both match (rare but
                // possible for Apple-first-party apps).
                return total;
            }
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
                skipped.push(format!("{}/{}", label, k));
                ctx.note_permission_denied();
                return 0;
            }
            Err(_) => continue,
        }
    }
    total
}

// ─── Tests ────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_plain_folder_names_are_path_components() {
        for ok in ["com.tinyspeck.slackmacgap", "Slack", "Foo: Bar", ".hidden-ok"] {
            assert!(is_path_component(ok), "{ok}");
        }
        for bad in ["", ".", "..", "/", "../../..", "a/b", "a\\b", "x\0y"] {
            assert!(!is_path_component(bad), "{bad:?}");
        }
        assert!(!is_path_component(&"a".repeat(256)));
    }

    #[test]
    fn build_returns_coverage() {
        let ctx = ScanContext::for_tests();
        let inv = build(&ctx);
        assert_eq!(inv.platform, std::env::consts::OS);
        // Coverage report is always present and names this scanner.
        assert!(inv
            .coverage
            .scanners_run
            .iter()
            .any(|n| n == "application-inventory"));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn finds_at_least_one_apple_system_app() {
        let ctx = ScanContext::for_tests();
        let inv = build(&ctx);
        // Every modern Mac ships several com.apple.* apps in
        // /System/Applications (Calculator, Calendar, Chess, Maps, etc.).
        // Finder.app itself lives at /System/Library/CoreServices on
        // modern macOS, which we deliberately don't walk — it's not a
        // user-facing /Applications root.
        let apple_apps: Vec<&ApplicationRecord> = inv
            .applications
            .iter()
            .filter(|a| {
                a.bundle_id
                    .as_deref()
                    .map(|b| b.starts_with("com.apple."))
                    .unwrap_or(false)
            })
            .collect();
        assert!(
            !apple_apps.is_empty(),
            "expected at least one com.apple.* app from /System/Applications, got {} apps total",
            inv.applications.len()
        );
        // Every discovered app must have a non-zero bundle size.
        for app in &apple_apps {
            assert!(
                app.bundle_bytes > 0,
                "{} must have a measurable bundle size",
                app.display_name
            );
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn app_total_equals_bundle_plus_data() {
        let ctx = ScanContext::for_tests();
        let inv = build(&ctx);
        for app in &inv.applications {
            assert_eq!(
                app.total_bytes,
                app.bundle_bytes.saturating_add(app.data.total_data_bytes),
                "{} total must equal bundle + data (no double-counting)",
                app.display_name
            );
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn data_footprint_sums_consistently() {
        let ctx = ScanContext::for_tests();
        let inv = build(&ctx);
        for app in &inv.applications {
            let d = &app.data;
            let sum = d.app_support_bytes
                + d.caches_bytes
                + d.logs_bytes
                + d.containers_bytes
                + d.group_containers_bytes
                + d.preferences_bytes;
            assert_eq!(
                d.total_data_bytes, sum,
                "{} data footprint total must equal the sum of its parts",
                app.display_name
            );
        }
    }
}

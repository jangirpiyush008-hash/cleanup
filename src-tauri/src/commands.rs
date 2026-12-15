// Tauri IPC surface. This is the only bridge between the sandboxed
// webview frontend and the OS-privileged Rust core. Every command here
// returns a serialized model — the frontend never sees a raw path or
// file handle.
//
// Phase 2 upgrades:
//  - `scan` now takes a `ScanRequest { mode, root? }` and emits per-scanner
//    progress via the Tauri event `mc:scan-progress`.
//  - A new `cancel_scan` command flips an AtomicBool the ScanContext reads.
//  - `cleanup` now requires the frontend to echo back the `session_id` of
//    the scan it was viewing — stale selections from a previous scan are
//    rejected before any filesystem work happens.

use crate::models::*;
use crate::platform;
use crate::safety::deletion::{DeletionEngine, Options as DeleteOptions};
use crate::scanners::{scanners_for_mode, ScanContext, ScanOutcome};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tauri::Emitter;

/// Global session state — the last scan report, so cleanup requests can
/// resolve item IDs back to the full ScanItem without the frontend
/// having to send the whole path payload back.
///
/// Guarded by a Mutex, held for the duration of scan / cleanup operations.
/// Also holds the current scan's cancel token so `cancel_scan` can flip it.
pub struct SessionState {
    pub last_report: Mutex<Option<ScanReport>>,
    pub current_cancel: Mutex<Option<Arc<AtomicBool>>>,
}

impl Default for SessionState {
    fn default() -> Self {
        Self {
            last_report: Mutex::new(None),
            current_cancel: Mutex::new(None),
        }
    }
}

#[tauri::command]
pub async fn volume_stats() -> VolumeStats {
    platform::home_volume_stats()
}

#[tauri::command]
pub async fn scan(
    app: tauri::AppHandle,
    state: tauri::State<'_, SessionState>,
    progress: tauri::State<'_, crate::progress::ProgressState>,
    req: Option<ScanRequest>,
) -> Result<ScanReport, String> {
    let req = req.unwrap_or_default();
    let started = chrono::Utc::now();
    let session_id = uuid::Uuid::new_v4().to_string();

    // Validate the custom-root requirement up front. Phase 9: the root is
    // canonicalised and checked (exists, is a folder, external drive really
    // is external) before any scanner sees it.
    let custom_root: Option<PathBuf> = match (req.mode, req.root.as_deref()) {
        (ScanMode::CustomFolder, None) | (ScanMode::ExternalDrive, None) => {
            return Err(format!(
                "{} requires a `root` path to scan.",
                req.mode.label()
            ));
        }
        (ScanMode::CustomFolder, Some(p)) | (ScanMode::ExternalDrive, Some(p)) => {
            Some(crate::scanners::storage_explorer::validate_scan_root(req.mode, p)?)
        }
        // Other modes have fixed roots; a stray `root` is ignored.
        _ => None,
    };
    let large_threshold =
        crate::scanners::large_files::validate_threshold(req.large_file_threshold)?;

    // Register a fresh cancel token for this scan.
    let cancel = Arc::new(AtomicBool::new(false));
    if let Ok(mut guard) = state.current_cancel.lock() {
        *guard = Some(cancel.clone());
    }

    // Progress channel — scanners push `ScanProgress` into `tx`, we forward
    // every event to the frontend via Tauri's event bus.
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<ScanProgress>();
    let app_for_events = app.clone();
    let event_task = tokio::spawn(async move {
        while let Some(progress) = rx.recv().await {
            let _ = app_for_events.emit("mc:scan-progress", &progress);
        }
    });

    let ctx = ScanContext::new(
        session_id.clone(),
        req.mode,
        custom_root,
        cancel.clone(),
        Some(tx),
    )
    .with_large_file_threshold(large_threshold);
    // Clones are cheap — ScanContext holds Arc/AtomicBool/Arc<Mutex>, all shared.
    // One clone for the blocking worker, one kept here to read the final snapshot.
    let ctx_for_work = ctx.clone();
    let ctx_for_snapshot = ctx.clone();
    let mode = req.mode;

    // Run selected scanners in parallel on the blocking pool using rayon.
    // Each scanner is independent; results merge at the end.
    let outcomes: Vec<(String, ScanOutcome)> = tokio::task::spawn_blocking(move || {
        use rayon::prelude::*;
        let scanners = scanners_for_mode(mode);
        scanners
            .into_par_iter()
            .map(|s| {
                let name = s.name().to_string();
                ctx_for_work.emit_progress(&name, 0, false);
                if ctx_for_work.is_cancelled() {
                    return (name, ScanOutcome { items: vec![], errors: vec![] });
                }
                let out = s.scan(&ctx_for_work);
                ctx_for_work.emit_progress(&name, out.items.len(), true);
                (name, out)
            })
            .collect()
    })
    .await
    .map_err(|e| format!("scan task failed: {}", e))?;

    let cancelled = cancel.load(Ordering::Relaxed);
    let mut items = Vec::new();
    let mut errors = Vec::new();
    let mut scanners_run = Vec::new();
    for (name, out) in outcomes {
        scanners_run.push(name);
        items.extend(out.items);
        errors.extend(out.errors);
    }

    // Phase 10: snapshot every item (identity, mtime, size, small-file
    // hash) so cleanup can prove nothing changed since the user reviewed it.
    let items = tokio::task::spawn_blocking(move || {
        use rayon::prelude::*;
        items.par_iter_mut().for_each(|i| {
            i.fingerprint = crate::safety::fingerprint::capture(std::path::Path::new(&i.path));
        });
        items
    })
    .await
    .map_err(|e| format!("fingerprint task failed: {}", e))?;

    let vol = platform::home_volume_stats();
    let coverage = ctx_for_snapshot.coverage_snapshot(scanners_run, cancelled);

    // Drop every ScanContext handle to close the last tx sender, then wait
    // for the event forwarder to drain and exit cleanly.
    drop(ctx);
    drop(ctx_for_snapshot);
    let _ = event_task.await;

    let report = ScanReport {
        session_id: session_id.clone(),
        mode: req.mode,
        started_at: started,
        finished_at: chrono::Utc::now(),
        items,
        errors,
        coverage,
        volume_total: vol.total,
        volume_free: vol.free,
        volume_used: vol.used,
    };

    // Cache for cleanup lookup.
    if let Ok(mut guard) = state.last_report.lock() {
        *guard = Some(report.clone());
    }
    // Clear the cancel token now that the scan is done.
    if let Ok(mut guard) = state.current_cancel.lock() {
        *guard = None;
    }
    // Phase 12: log the scan (summary only, no paths) and award XP for a
    // finished scan. A stopped scan is logged but earns nothing.
    progress.log("scan", crate::progress::scan_summary(&report));
    if !report.coverage.scanners_cancelled {
        use crate::progress::Kind;
        let mut kinds = vec![Kind::ScanCompleted];
        if matches!(report.mode, ScanMode::Deep | ScanMode::FullSystem) {
            kinds.push(Kind::DeepScan);
        }
        if report.items.iter().any(|i| i.risk == RiskLevel::Protected) {
            kinds.push(Kind::ProtectedFound);
        }
        emit_award(&app, progress.award_all(&kinds));
    }

    Ok(report)
}

#[tauri::command]
pub async fn cancel_scan(state: tauri::State<'_, SessionState>) -> Result<bool, String> {
    if let Ok(guard) = state.current_cancel.lock() {
        if let Some(c) = guard.as_ref() {
            c.store(true, Ordering::Relaxed);
            return Ok(true);
        }
    }
    Ok(false)
}

#[tauri::command]
pub async fn is_app_running(name: String) -> bool {
    platform::is_app_running(&name)
}

/// Map a `CleanupRequest` onto items of the current report.
///   - Requires a report and a matching `session_id` — if the user re-scanned
///     between selecting and clicking "Clean up", the stale selection is
///     refused before any filesystem work.
///   - Phase 10 cross-check: every resolved item's id must equal
///     SHA-256(path) re-derived now, so an id can only ever name the path it
///     was minted for.
///   - Unknown ids are an error, not silently dropped: the user must see
///     exactly what will happen.
pub fn resolve_cleanup_items(
    report: Option<&ScanReport>,
    req: &CleanupRequest,
) -> Result<Vec<ScanItem>, String> {
    let report = report.ok_or("No scan has been performed yet.".to_string())?;
    if report.session_id != req.session_id {
        return Err(
            "Scan session mismatch — the list you selected from has been replaced. \
             Please re-run the scan and select again."
                .into(),
        );
    }
    let wanted: std::collections::HashSet<&String> = req.item_ids.iter().collect();
    let items: Vec<ScanItem> =
        report.items.iter().filter(|i| wanted.contains(&i.id)).cloned().collect();
    if items.is_empty() {
        return Err("No matching items to clean.".into());
    }
    if items.len() != wanted.len() {
        return Err(format!(
            "{} selected item(s) are not in the current scan. Please re-run the scan.",
            wanted.len() - items.len()
        ));
    }
    if let Some(bad) = items.iter().find(|i| crate::safety::fingerprint::path_id(&i.path) != i.id) {
        return Err(format!("Item id does not match its path ({}); refusing to clean.", bad.path));
    }
    Ok(items)
}

#[tauri::command]
pub async fn cleanup(
    app: tauri::AppHandle,
    state: tauri::State<'_, SessionState>,
    progress: tauri::State<'_, crate::progress::ProgressState>,
    req: CleanupRequest,
) -> Result<CleanupSummary, String> {
    // 1. Resolve item IDs back to the full ScanItems from the cached report.
    let items: Vec<ScanItem> = {
        let guard = state
            .last_report
            .lock()
            .map_err(|_| "state lock poisoned".to_string())?;
        resolve_cleanup_items(guard.as_ref(), &req)?
    };

    let results = tokio::task::spawn_blocking(move || {
        DeletionEngine::move_batch_to_trash(items, DeleteOptions::default())
    })
    .await
    .map_err(|e| format!("cleanup task failed: {}", e))?;

    let total_reclaimed: u64 = results
        .iter()
        .filter_map(|r| match r.outcome {
            DeletionOutcome::MovedToTrash => Some(r.bytes_reclaimed),
            _ => None,
        })
        .sum();

    let vol = platform::home_volume_stats();
    let summary = CleanupSummary {
        results,
        total_reclaimed,
        volume_free_after: vol.free,
        volume_used_after: vol.used,
    };

    // Phase 12: XP only after the Trash confirmed at least one move, and a
    // flat amount — never scaled by bytes. A dry run of the same scan first
    // earns the "careful cleanup" bonus.
    progress.log("cleanup", crate::progress::cleanup_summary(&summary));
    let moved = summary.results.iter().any(|r| matches!(r.outcome, DeletionOutcome::MovedToTrash));
    if moved {
        use crate::progress::Kind;
        let mut kinds = vec![Kind::CleanupConfirmed];
        let careful = progress
            .dry_run_session
            .lock()
            .map(|g| g.as_deref() == Some(req.session_id.as_str()))
            .unwrap_or(false);
        if careful {
            kinds.push(Kind::CarefulCleanup);
        }
        emit_award(&app, progress.award_all(&kinds));
    }
    Ok(summary)
}

fn emit_award(app: &tauri::AppHandle, r: crate::progress::AwardResult) {
    if r.xp > 0 || r.level_up.is_some() || !r.unlocked.is_empty() {
        let _ = app.emit("mc:progress", &r);
    }
}

/// Phase 11: the real dry run. Resolves the selection exactly like
/// `cleanup`, then runs only `DeletionEngine::preflight` — the same safety
/// gate cleanup uses — on each item. Nothing is moved, renamed or written.
#[tauri::command]
pub async fn cleanup_preflight(
    app: tauri::AppHandle,
    state: tauri::State<'_, SessionState>,
    progress: tauri::State<'_, crate::progress::ProgressState>,
    req: CleanupRequest,
) -> Result<Vec<PreflightVerdict>, String> {
    let items: Vec<ScanItem> = {
        let guard = state
            .last_report
            .lock()
            .map_err(|_| "state lock poisoned".to_string())?;
        resolve_cleanup_items(guard.as_ref(), &req)?
    };
    let verdicts = tokio::task::spawn_blocking(move || preflight_all(items))
        .await
        .map_err(|e| format!("preflight task failed: {}", e))?;

    // Phase 12: a dry run is the careful habit we reward.
    let pass = verdicts.iter().filter(|v| v.would_move).count();
    progress.log("dry-run", serde_json::json!({ "pass": pass, "refused": verdicts.len() - pass }));
    if let Ok(mut g) = progress.dry_run_session.lock() {
        *g = Some(req.session_id.clone());
    }
    emit_award(&app, progress.award_all(&[crate::progress::Kind::DryRun]));
    Ok(verdicts)
}

// ─── Phase 12: progress + activity ───────────────────────────────

#[tauri::command]
pub async fn progress_status(
    progress: tauri::State<'_, crate::progress::ProgressState>,
) -> Result<crate::progress::ProgressStatus, String> {
    let guard = progress.store.lock().map_err(|_| "progress lock poisoned".to_string())?;
    match guard.as_ref() {
        Some(store) => store.status().map_err(|e| e.to_string()),
        None => Err("Progress isn't available on this Mac right now.".into()),
    }
}

/// UI-only events (allow-listed, capped per day). Work events such as scans,
/// dry runs and cleanups are recorded by their own commands.
#[tauri::command]
pub async fn progress_record(
    app: tauri::AppHandle,
    progress: tauri::State<'_, crate::progress::ProgressState>,
    kind: String,
) -> Result<crate::progress::AwardResult, String> {
    let k = crate::progress::Kind::from_ui(&kind).ok_or_else(|| format!("Unknown progress event: {}", kind))?;
    let r = progress.award_all(&[k]);
    emit_award(&app, r.clone());
    Ok(r)
}

#[tauri::command]
pub async fn progress_reset(
    progress: tauri::State<'_, crate::progress::ProgressState>,
) -> Result<(), String> {
    let mut guard = progress.store.lock().map_err(|_| "progress lock poisoned".to_string())?;
    match guard.as_mut() {
        Some(store) => store.reset().map_err(|e| e.to_string()),
        None => Ok(()),
    }
}

#[tauri::command]
pub async fn activity_list(
    progress: tauri::State<'_, crate::progress::ProgressState>,
    limit: Option<i64>,
) -> Result<Vec<crate::progress::ActivityEntry>, String> {
    let guard = progress.store.lock().map_err(|_| "progress lock poisoned".to_string())?;
    match guard.as_ref() {
        Some(store) => store.activity(limit.unwrap_or(200).clamp(1, 500)).map_err(|e| e.to_string()),
        None => Ok(vec![]),
    }
}

#[tauri::command]
pub async fn activity_clear(
    progress: tauri::State<'_, crate::progress::ProgressState>,
) -> Result<(), String> {
    let guard = progress.store.lock().map_err(|_| "progress lock poisoned".to_string())?;
    match guard.as_ref() {
        Some(store) => store.clear_activity().map_err(|e| e.to_string()),
        None => Ok(()),
    }
}

pub fn preflight_all(items: Vec<ScanItem>) -> Vec<PreflightVerdict> {
    let opts = DeleteOptions::default();
    items
        .into_iter()
        .map(|item| match DeletionEngine::preflight(&item, &opts) {
            Ok(_) => PreflightVerdict { item, would_move: true, reason: None },
            Err(reason) => PreflightVerdict { item, would_move: false, reason: Some(reason) },
        })
        .collect()
}

#[tauri::command]
pub async fn open_trash() -> Result<(), String> {
    open_trash_platform().map_err(|e| format!("{}", e))
}

#[cfg(target_os = "macos")]
fn open_trash_platform() -> std::io::Result<()> {
    let trash = platform::home().join(".Trash");
    std::process::Command::new("open").arg(trash).spawn()?;
    Ok(())
}
#[cfg(target_os = "windows")]
fn open_trash_platform() -> std::io::Result<()> {
    std::process::Command::new("explorer")
        .arg("shell:RecycleBinFolder")
        .spawn()?;
    Ok(())
}
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn open_trash_platform() -> std::io::Result<()> {
    Ok(())
}

// ─── Phase 4: Application inventory ───────────────────────────────

/// Returns the structured per-app storage inventory. Read-only — does not
/// propose or perform any cleanup.
#[tauri::command]
pub async fn app_inventory() -> Result<crate::models::AppInventory, String> {
    tokio::task::spawn_blocking(move || {
        let cancel = Arc::new(AtomicBool::new(false));
        let ctx = ScanContext::new(
            uuid::Uuid::new_v4().to_string(),
            ScanMode::Deep,
            None,
            cancel,
            None,
        );
        crate::scanners::application_inventory::build(&ctx)
    })
    .await
    .map_err(|e| format!("app_inventory task failed: {}", e))
}

// ─── Phase 5a: WhatsApp analyzer ──────────────────────────────────

/// Returns a per-sub-area breakdown of WhatsApp storage. Read-only —
/// classification only. The existing WhatsAppProtectedScanner still runs
/// as part of the main scan and blocks deletion at the ProtectedPaths
/// layer; this command gives the Application Intelligence screen a
/// detailed view so users can see where their WhatsApp GBs actually live.
/// Phase 6: Per-browser, per-profile structured data report.
/// Separate from the existing BrowserCacheScanner (which still runs as
/// part of the main scan and classifies top-level cache dirs as cleanup
/// candidates). This gives the Browser Cleaner screen a profile-aware
/// breakdown across Chrome / Brave / Edge / Arc / Dia / Firefox / Safari.
#[tauri::command]
pub async fn browser_data_report() -> Result<crate::models::BrowserDataReport, String> {
    tokio::task::spawn_blocking(move || {
        let cancel = Arc::new(AtomicBool::new(false));
        let ctx = ScanContext::new(
            uuid::Uuid::new_v4().to_string(),
            ScanMode::Deep,
            None,
            cancel,
            None,
        );
        crate::scanners::browser_data::build(&ctx)
    })
    .await
    .map_err(|e| format!("browser_data_report task failed: {}", e))
}

/// Phase 5b: Telegram / Discord / Slack / Teams / Zoom analysis.
/// Phase 9: size tree for the treemap. `root` defaults to the home folder;
/// a supplied root is validated like a CustomFolder scan root. Read-only,
/// stays on one filesystem. Cancellable via `cancel_scan`.
#[tauri::command]
pub async fn storage_explorer(
    state: tauri::State<'_, SessionState>,
    root: Option<String>,
    max_depth: Option<u32>,
    top_children: Option<u32>,
) -> Result<crate::models::StorageExplorerReport, String> {
    use crate::scanners::storage_explorer::{explore, validate_scan_root, ExploreOptions};
    let root = match root.as_deref() {
        Some(p) => validate_scan_root(ScanMode::CustomFolder, p)?,
        None => platform::home(),
    };
    let opts = ExploreOptions::clamped(max_depth, top_children);
    let cancel = Arc::new(AtomicBool::new(false));
    if let Ok(mut guard) = state.current_cancel.lock() {
        *guard = Some(cancel.clone());
    }
    let report = tokio::task::spawn_blocking(move || {
        let ctx = ScanContext::new(uuid::Uuid::new_v4().to_string(), ScanMode::CustomFolder, Some(root.clone()), cancel, None);
        explore(&ctx, &root, opts)
    })
    .await
    .map_err(|e| format!("storage_explorer task failed: {}", e));
    if let Ok(mut guard) = state.current_cancel.lock() {
        *guard = None;
    }
    report
}

/// Phase 9: large-file threshold presets for the UI.
#[tauri::command]
pub async fn large_file_presets() -> Vec<crate::models::LargeFilePreset> {
    crate::scanners::large_files::presets()
}

/// Phase 8b: perceptual near-duplicate images (dHash). Recommendation
/// only — every image Protected, never auto-selectable. `threshold` is the
/// max Hamming distance of 64 bits (default 8, clamped to 16).
#[tauri::command]
pub async fn near_duplicate_report(
    threshold: Option<u32>,
) -> Result<crate::models::NearDuplicateReport, String> {
    tokio::task::spawn_blocking(move || {
        let cancel = Arc::new(AtomicBool::new(false));
        let ctx = ScanContext::new(
            uuid::Uuid::new_v4().to_string(),
            ScanMode::Deep,
            None,
            cancel,
            None,
        );
        crate::scanners::near_duplicates::build(&ctx, threshold)
    })
    .await
    .map_err(|e| format!("near_duplicate_report task failed: {}", e))
}

/// Phase 8a: exact-duplicate report over the personal folders. Read-only;
/// every copy is Protected; the keep-suggestion is a recommendation only.
/// `min_size_bytes` defaults to 1 MB.
#[tauri::command]
pub async fn duplicate_report(
    min_size_bytes: Option<u64>,
) -> Result<crate::models::DuplicateReport, String> {
    tokio::task::spawn_blocking(move || {
        let cancel = Arc::new(AtomicBool::new(false));
        let ctx = ScanContext::new(
            uuid::Uuid::new_v4().to_string(),
            ScanMode::Deep,
            None,
            cancel,
            None,
        );
        crate::scanners::duplicates::build(&ctx, min_size_bytes)
    })
    .await
    .map_err(|e| format!("duplicate_report task failed: {}", e))
}

/// Phase 7: informational photos + media report over ~/Pictures,
/// ~/Movies (Videos on Windows) and ~/Downloads. Read-only, stat-only;
/// produces no cleanup candidates.
#[tauri::command]
pub async fn media_report() -> Result<crate::models::MediaReport, String> {
    tokio::task::spawn_blocking(move || {
        let cancel = Arc::new(AtomicBool::new(false));
        let ctx = ScanContext::new(
            uuid::Uuid::new_v4().to_string(),
            ScanMode::Deep,
            None,
            cancel,
            None,
        );
        crate::scanners::photo_library::build(&ctx)
    })
    .await
    .map_err(|e| format!("media_report task failed: {}", e))
}

#[tauri::command]
pub async fn messaging_report() -> Result<crate::models::MessagingReport, String> {
    tokio::task::spawn_blocking(move || {
        let cancel = Arc::new(AtomicBool::new(false));
        let ctx = ScanContext::new(
            uuid::Uuid::new_v4().to_string(),
            ScanMode::Deep,
            None,
            cancel,
            None,
        );
        crate::scanners::messaging_apps::build(&ctx)
    })
    .await
    .map_err(|e| format!("messaging_report task failed: {}", e))
}

#[tauri::command]
pub async fn whatsapp_report() -> Result<crate::models::WhatsAppReport, String> {
    tokio::task::spawn_blocking(move || {
        let cancel = Arc::new(AtomicBool::new(false));
        let ctx = ScanContext::new(
            uuid::Uuid::new_v4().to_string(),
            ScanMode::Deep,
            None,
            cancel,
            None,
        );
        crate::scanners::whatsapp_analyzer::build(&ctx)
    })
    .await
    .map_err(|e| format!("whatsapp_report task failed: {}", e))
}

// ─── Phase 3: Permission manager ──────────────────────────────────

#[tauri::command]
pub async fn permission_report() -> crate::platform::permissions::PermissionReport {
    crate::platform::permissions::probe_all()
}

/// Opens an OS deep-link URL (x-apple.systempreferences: on macOS,
/// ms-settings: on Windows). Returns Err if the id is unknown or has no
/// deep link on this platform.
#[tauri::command]
pub async fn permission_open_settings(id: String) -> Result<(), String> {
    let report = crate::platform::permissions::probe_all();
    let perm = report
        .permissions
        .iter()
        .find(|p| p.id == id)
        .ok_or_else(|| format!("Unknown permission id: {}", id))?;
    let link = perm
        .deep_link
        .as_ref()
        .ok_or_else(|| format!("No deep-link available for '{}' on this platform.", id))?;
    open_url(link).map_err(|e| format!("Could not open settings: {}", e))
}

#[cfg(target_os = "macos")]
fn open_url(url: &str) -> std::io::Result<()> {
    std::process::Command::new("open").arg(url).spawn().map(|_| ())
}
#[cfg(target_os = "windows")]
fn open_url(url: &str) -> std::io::Result<()> {
    std::process::Command::new("cmd")
        .args(["/C", "start", "", url])
        .spawn()
        .map(|_| ())
}
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn open_url(_url: &str) -> std::io::Result<()> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "deep-link open not supported on this platform",
    ))
}

#[tauri::command]
pub async fn app_meta() -> HashMap<String, String> {
    let mut m = HashMap::new();
    m.insert("platform".into(), std::env::consts::OS.into());
    m.insert("arch".into(), std::env::consts::ARCH.into());
    m.insert("home".into(), platform::home().to_string_lossy().into_owned());
    m.insert("version".into(), env!("CARGO_PKG_VERSION").into());
    m.insert(
        "scanner_count".into(),
        crate::scanners::all_scanners().len().to_string(),
    );
    m
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{Category, RiskLevel};

    fn report_with(paths: &[&str]) -> ScanReport {
        ScanReport {
            session_id: "S1".into(),
            items: paths
                .iter()
                .map(|p| ScanItem::new((*p).into(), 1, "x", Category::Other, RiskLevel::SafeToClean, "", "", None))
                .collect(),
            ..Default::default()
        }
    }

    fn req(session: &str, ids: Vec<String>) -> CleanupRequest {
        CleanupRequest { session_id: session.into(), item_ids: ids }
    }

    #[test]
    fn resolve_requires_report_and_matching_session() {
        let r = report_with(&["/tmp/a"]);
        let id = r.items[0].id.clone();
        assert!(resolve_cleanup_items(None, &req("S1", vec![id.clone()])).is_err());
        assert!(resolve_cleanup_items(Some(&r), &req("OLD", vec![id.clone()])).unwrap_err().contains("session mismatch"));
        assert_eq!(resolve_cleanup_items(Some(&r), &req("S1", vec![id])).unwrap().len(), 1);
    }

    #[test]
    fn unknown_ids_are_an_error_not_silently_dropped() {
        let r = report_with(&["/tmp/a", "/tmp/b"]);
        let ids = vec![r.items[0].id.clone(), "f".repeat(64)];
        assert!(resolve_cleanup_items(Some(&r), &req("S1", ids)).unwrap_err().contains("not in the current scan"));
    }

    #[test]
    fn id_path_cross_check_rejects_tampered_report() {
        let mut r = report_with(&["/tmp/cache"]);
        let id = r.items[0].id.clone();
        r.items[0].path = "/Users/me/Documents".into(); // id no longer names this path
        let err = resolve_cleanup_items(Some(&r), &req("S1", vec![id])).unwrap_err();
        assert!(err.contains("does not match its path"), "{}", err);
    }

    #[test]
    fn preflight_reports_verdicts_and_never_touches_files() {
        let dir = std::env::temp_dir().join(format!("mc-preflight-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("cache.bin");
        std::fs::write(&f, b"regenerable").unwrap();
        let path = f.to_string_lossy().into_owned();
        let mut ok = ScanItem::new(path.clone(), 11, "cache", Category::Temp, RiskLevel::SafeToClean, "", "", None);
        ok.fingerprint = crate::safety::fingerprint::capture(&f);
        let prot = ScanItem::new(path.clone(), 11, "same file, protected", Category::Other, RiskLevel::Protected, "", "", None);
        let unfp = ScanItem::new(path.clone(), 11, "no fingerprint", Category::Temp, RiskLevel::SafeToClean, "", "", None);

        let v = preflight_all(vec![ok, prot, unfp]);
        assert!(v[0].would_move, "{:?}", v[0].reason);
        assert!(!v[1].would_move && v[1].reason.as_deref().unwrap().contains("Protected"));
        assert!(!v[2].would_move);
        assert!(f.exists(), "a dry run must never move anything");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

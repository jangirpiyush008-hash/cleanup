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
use crate::engine::{self, CandidateSet};
use crate::history::HistoryState;
use crate::safety::authorize::{Authorizer, CleanupScope};
use crate::safety::deletion::{DeletionEngine, Options as DeleteOptions};
use crate::safety::rules::ProtectionRules;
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
    /// Phase 13: cancel flags for the read-only report screens
    /// (duplicates, media, storage …), keyed by task name.
    pub tasks: TaskRegistry,
    /// v4: lists built by other features (uninstall, build output,
    /// duplicates). Newest last; only a few are kept.
    pub sets: Mutex<Vec<CandidateSet>>,
}

const MAX_SETS: usize = 8;

impl SessionState {
    pub fn keep_set(&self, set: CandidateSet) {
        if let Ok(mut g) = self.sets.lock() {
            if g.len() >= MAX_SETS {
                g.remove(0);
            }
            g.push(set);
        }
    }

    /// The items a request names, with the scope the backend gave their
    /// list. The frontend can choose items but never the scope.
    pub fn resolve(&self, req: &CleanupRequest) -> Result<CandidateSet, String> {
        let set = self.sets.lock().map_err(|_| "state lock poisoned")?.iter().find(|s| s.session_id == req.session_id).cloned();
        if let Some(mut s) = set {
            s.items = pick(&s.items, req)?;
            return Ok(s);
        }
        let g = self.last_report.lock().map_err(|_| "state lock poisoned")?;
        let items = resolve_cleanup_items(g.as_ref(), req)?;
        Ok(CandidateSet { session_id: req.session_id.clone(), scope: CleanupScope::Standard, title: "Cleanup".into(), items })
    }
}

/// The user's protection rules. An unreadable store is an error, never "no
/// rules": scans and cleanups stop rather than ignore a protection.
pub fn load_rules(history: &HistoryState) -> Result<ProtectionRules, String> {
    history.with(|h| h.setting("rules"))
}

impl Default for SessionState {
    fn default() -> Self {
        Self {
            last_report: Mutex::new(None),
            current_cancel: Mutex::new(None),
            tasks: TaskRegistry::default(),
            sets: Mutex::default(),
        }
    }
}

/// Error string a report command returns when it was stopped. The
/// frontend shows "Stopped" for it instead of an error.
pub const CANCELLED: &str = "cancelled";

/// Phase 13: one cancel flag per running report, keyed by task name
/// ("duplicates", "media", "storage" …). Each report screen can be stopped
/// on its own without touching the main scan's flag. Starting a task that
/// is already running stops the older run first.
#[derive(Default)]
pub struct TaskRegistry(Mutex<HashMap<String, Arc<AtomicBool>>>);

impl TaskRegistry {
    pub fn begin(&self, name: &str) -> Arc<AtomicBool> {
        let flag = Arc::new(AtomicBool::new(false));
        if let Ok(mut map) = self.0.lock() {
            if let Some(old) = map.insert(name.to_string(), flag.clone()) {
                old.store(true, Ordering::Relaxed);
            }
        }
        flag
    }

    /// Drop the entry, but only if it is still this run's flag.
    pub fn finish(&self, name: &str, flag: &Arc<AtomicBool>) {
        if let Ok(mut map) = self.0.lock() {
            if map.get(name).map_or(false, |f| Arc::ptr_eq(f, flag)) {
                map.remove(name);
            }
        }
    }

    pub fn cancel(&self, name: &str) -> bool {
        match self.0.lock() {
            Ok(map) => match map.get(name) {
                Some(f) => {
                    f.store(true, Ordering::Relaxed);
                    true
                }
                None => false,
            },
            Err(_) => false,
        }
    }

    pub fn running(&self) -> Vec<String> {
        let mut v: Vec<String> = self.0.lock().map(|m| m.keys().cloned().collect()).unwrap_or_default();
        v.sort();
        v
    }
}

/// Run a read-only report on a blocking thread as a named, cancellable
/// task. A run that was stopped returns `Err(CANCELLED)` so a partial
/// report is never shown as a complete one.
pub(crate) async fn run_report<T, F>(state: &SessionState, task: &'static str, f: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce(Arc<AtomicBool>) -> T + Send + 'static,
{
    let cancel = state.tasks.begin(task);
    let flag = cancel.clone();
    let out = tokio::task::spawn_blocking(move || f(flag))
        .await
        .map_err(|e| format!("{} task failed: {}", task, e));
    state.tasks.finish(task, &cancel);
    let out = out?;
    if cancel.load(Ordering::Relaxed) {
        return Err(CANCELLED.to_string());
    }
    Ok(out)
}

/// A fresh context for a report run over the default (home) roots.
pub(crate) fn report_ctx(cancel: Arc<AtomicBool>) -> ScanContext {
    ScanContext::new(uuid::Uuid::new_v4().to_string(), ScanMode::Deep, None, cancel, None)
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
    dstate: tauri::State<'_, DiscoveryState>,
    history: tauri::State<'_, HistoryState>,
    req: Option<ScanRequest>,
) -> Result<ScanReport, String> {
    // Reading still works without the store; the rows then show nothing as
    // protected by a rule, and cleanup itself refuses to start.
    let rules = load_rules(&history).unwrap_or_default();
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
    .with_large_file_threshold(large_threshold)
    .with_rules(rules);
    let mode = req.mode;

    // v3.1: a Full System scan also runs the universal discovery engine
    // (every readable folder, hidden ones included) next to the cleanup
    // scanners. It shares the scan's cancel flag and can be paused.
    let discovery = if mode == ScanMode::FullSystem {
        let pause = dstate.begin_pause("scan");
        let live = Arc::new(crate::discovery::walker::Live::default());
        let ctl = crate::discovery::walker::Control { cancel: cancel.clone(), pause: pause.clone(), throttle: None };
        let dreq = DiscoveryRequest {
            scope: DiscoveryScope::FullSystem,
            root: None,
            performance: req.performance.unwrap_or_default(),
            include_external: req.include_external.unwrap_or(false),
        };
        let emitter = spawn_discovery_emitter(app.clone(), "scan", live.clone(), pause, dreq.scope, dreq.performance);
        Some((ctl, live, dreq, emitter))
    } else {
        None
    };
    let disc_parts = discovery.as_ref().map(|(ctl, live, dreq, _)| (ctl.clone(), live.clone(), dreq.clone()));

    // The context (and with it the last progress sender) is dropped when
    // the blocking work ends, so the event forwarder drains and exits.
    let (report, index) = tokio::task::spawn_blocking(move || {
        match disc_parts {
            None => (scan_blocking(&ctx, mode, started), None),
            Some((ctl, live, dreq)) => {
                let home = platform::home();
                let (mut report, out) = rayon::join(
                    || scan_blocking(&ctx, mode, started),
                    || crate::discovery::run(&dreq, None, &ctl, &live, &home),
                );
                report.intelligence = Some(Box::new(out.report));
                (report, Some(out.index))
            }
        }
    })
    .await
    .map_err(|e| format!("scan task failed: {}", e))?;
    let _ = event_task.await;
    if let Some((_, _, _, emitter)) = discovery {
        emitter.finish().await;
        dstate.end_pause("scan");
    }
    if let Some(ix) = index {
        dstate.set_index(ix);
    }
    if let Some(r) = report.intelligence.as_deref() {
        dstate.remember(r, &history);
    }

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

/// Phase 13: the whole scan pipeline without Tauri — run the mode's
/// scanners in parallel, fingerprint every item, snapshot coverage and
/// volume stats. The `scan` command wraps it; the end-to-end tests call it
/// directly. Read-only.
pub fn scan_blocking(ctx: &ScanContext, mode: ScanMode, started: chrono::DateTime<chrono::Utc>) -> ScanReport {
    use rayon::prelude::*;
    let outcomes: Vec<(String, ScanOutcome)> = scanners_for_mode(mode)
        .into_par_iter()
        .map(|s| {
            let name = s.name().to_string();
            ctx.emit_progress(&name, 0, false);
            if ctx.is_cancelled() {
                return (name, ScanOutcome { items: vec![], errors: vec![] });
            }
            let out = s.scan(ctx);
            ctx.emit_progress(&name, out.items.len(), true);
            (name, out)
        })
        .collect();

    let cancelled = ctx.is_cancelled();
    let mut items = Vec::new();
    let mut errors = Vec::new();
    let mut scanners_run = Vec::new();
    for (name, out) in outcomes {
        items.extend(out.items.into_iter().map(|mut i| {
            i.scanner = name.clone();
            i
        }));
        errors.extend(out.errors);
        scanners_run.push(name);
    }

    // v4: one row per path (two scanners can find the same folder), then
    // measure, attribute, fingerprint (Phase 10) and decide eligibility.
    let mut items = crate::scanners::merge::merge(items);
    let home = platform::home();
    let apps = {
        let c = ctx.cancel.clone();
        use crate::discovery::attribution::{app_roots, discover_apps, AppIndex};
        AppIndex::new(discover_apps(&app_roots(&home), &move || c.load(Ordering::Relaxed)))
    };
    items.par_iter_mut().for_each(|i: &mut ScanItem| {
        crate::scanners::merge::enrich(i, &ctx.rules, &crate::safety::authorize::CleanupScope::Standard, Some((&apps, &home)), false);
    });

    let vol = platform::home_volume_stats();
    ScanReport {
        session_id: ctx.session_id.clone(),
        mode,
        started_at: started,
        finished_at: chrono::Utc::now(),
        items,
        errors,
        coverage: ctx.coverage_snapshot(scanners_run, cancelled),
        volume_total: vol.total,
        volume_free: vol.free,
        volume_used: vol.used,
        intelligence: None,
    }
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

/// Phase 13: stop one running report screen ("duplicates", "near",
/// "media", "storage", "apps", "whatsapp", "messaging", "browsers").
/// Returns whether such a task was running.
#[tauri::command]
pub async fn cancel_task(state: tauri::State<'_, SessionState>, task: String) -> Result<bool, String> {
    Ok(state.tasks.cancel(&task))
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
    pick(&report.items, req)
}

fn pick(all: &[ScanItem], req: &CleanupRequest) -> Result<Vec<ScanItem>, String> {
    let wanted: std::collections::HashSet<&String> = req.item_ids.iter().collect();
    let mut found = std::collections::HashSet::new();
    let items: Vec<ScanItem> = all.iter().filter(|i| wanted.contains(&i.id) && found.insert(&i.id)).cloned().collect();
    if items.is_empty() {
        return Err("No matching items to clean.".into());
    }
    if items.len() != wanted.len() {
        return Err(format!(
            "{} selected item(s) are not in the current scan. Please re-run the scan.",
            wanted.len().saturating_sub(items.len())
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
    window: tauri::WebviewWindow,
    state: tauri::State<'_, SessionState>,
    progress: tauri::State<'_, crate::progress::ProgressState>,
    history: tauri::State<'_, HistoryState>,
    req: CleanupRequest,
) -> Result<CleanupSummary, String> {
    // v3.1: only the main window may clean (the MacBot companion window
    // is decoration and never asks for deletions).
    require_main_window(&window)?;
    let set = state.resolve(&req)?;
    engine::check_selection(&set.items, &set.scope)?;
    let rules = load_rules(&history)?;

    // One item at a time, so MacBot can react to each real outcome.
    let _ = app.emit("mc:cleanup-started", serde_json::json!({ "count": set.items.len() }));
    let handle = app.clone();
    let run = tokio::task::spawn_blocking(move || {
        use tauri::Manager;
        let history = handle.state::<HistoryState>();
        let auth = Authorizer::new(rules, set.scope);
        engine::run(set.items, &set.title, &auth, &history, &engine::SystemTrash, &mut |r| {
            let _ = handle.emit("mc:cleanup-item", serde_json::json!({
                "id": r.item.id,
                "outcome": match r.outcome {
                    DeletionOutcome::MovedToTrash => "moved-to-trash",
                    DeletionOutcome::Skipped { .. } => "skipped",
                    DeletionOutcome::Failed { .. } => "failed",
                },
                "bytes": r.bytes_reclaimed,
            }));
        })
    })
    .await
    .map_err(|e| format!("cleanup task failed: {}", e))
    .and_then(|r| r);
    let run = match run {
        Ok(r) => r,
        Err(e) => {
            let _ = app.emit("mc:cleanup-finished", serde_json::json!({ "moved": 0, "total": 0 }));
            return Err(e);
        }
    };
    let results = run.results;

    let total_reclaimed: u64 = results
        .iter()
        .filter_map(|r| match r.outcome {
            DeletionOutcome::MovedToTrash => Some(r.bytes_reclaimed),
            _ => None,
        })
        .sum();

    let vol = platform::home_volume_stats();
    let moved_n = results.iter().filter(|r| matches!(r.outcome, DeletionOutcome::MovedToTrash)).count();
    let _ = app.emit("mc:cleanup-finished", serde_json::json!({ "moved": moved_n, "total": results.len() }));
    let summary = CleanupSummary {
        results,
        total_reclaimed,
        volume_free_after: vol.free,
        volume_used_after: vol.used,
        operation_id: Some(run.operation_id),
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
/// `cleanup`, then runs only the authorization step
/// cleanup uses — on each item. Nothing is moved, renamed or written.
#[tauri::command]
pub async fn cleanup_preflight(
    app: tauri::AppHandle,
    window: tauri::WebviewWindow,
    state: tauri::State<'_, SessionState>,
    progress: tauri::State<'_, crate::progress::ProgressState>,
    history: tauri::State<'_, HistoryState>,
    req: CleanupRequest,
) -> Result<Vec<PreflightVerdict>, String> {
    require_main_window(&window)?;
    let set = state.resolve(&req)?;
    engine::check_selection(&set.items, &set.scope)?;
    let rules = load_rules(&history)?;
    let verdicts = tokio::task::spawn_blocking(move || engine::preview(set.items, &Authorizer::new(rules, set.scope)))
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
pub async fn app_inventory(
    state: tauri::State<'_, SessionState>,
) -> Result<crate::models::AppInventory, String> {
    run_report(&state, "apps", move |cancel| crate::scanners::application_inventory::build(&report_ctx(cancel))).await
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
pub async fn browser_data_report(
    state: tauri::State<'_, SessionState>,
) -> Result<crate::models::BrowserDataReport, String> {
    run_report(&state, "browsers", move |cancel| crate::scanners::browser_data::build(&report_ctx(cancel))).await
}

/// Phase 5b: Telegram / Discord / Slack / Teams / Zoom analysis.
/// Phase 9: size tree for the treemap. `root` defaults to the home folder;
/// a supplied root is validated like a CustomFolder scan root. Read-only,
/// stays on one filesystem. Cancellable via `cancel_task("storage")`.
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
    run_report(&state, "storage", move |cancel| {
        let ctx = ScanContext::new(uuid::Uuid::new_v4().to_string(), ScanMode::CustomFolder, Some(root.clone()), cancel, None);
        explore(&ctx, &root, opts)
    })
    .await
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
    state: tauri::State<'_, SessionState>,
    cache: tauri::State<'_, crate::commands_v4::Cache>,
    threshold: Option<u32>,
    root: Option<String>,
) -> Result<crate::models::NearDuplicateReport, String> {
    use crate::scanners::near_duplicates::{build, build_with, NearOptions, NearRoot, DEFAULT_THRESHOLD};
    let root = report_root(root.as_deref())?;
    run_report(&state, "near", move |cancel| {
        let ctx = report_ctx(cancel);
        match root {
            None => build(&ctx, threshold),
            Some((label, path)) => {
                let opts = NearOptions { threshold: threshold.unwrap_or(DEFAULT_THRESHOLD).min(16), ..Default::default() };
                build_with(&ctx, &[NearRoot { label, path }], &opts)
            }
        }
    })
    .await
    .map(|r| {
        cache.allow_previews(r.groups.iter().flat_map(|g| g.files.iter().map(|f| f.path.clone())));
        r
    })
}

/// Phase 13: an optional folder for the duplicates / similar photos /
/// media screens. Validated exactly like a folder-scan root (canonical,
/// exists, is a folder). `None` means the default personal folders.
pub(crate) fn report_root(root: Option<&str>) -> Result<Option<(String, PathBuf)>, String> {
    match root {
        None => Ok(None),
        Some(p) => {
            let path = crate::scanners::storage_explorer::validate_scan_root(ScanMode::CustomFolder, p)?;
            let label = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.to_string_lossy().into_owned());
            Ok(Some((label, path)))
        }
    }
}

/// Phase 8a: exact-duplicate report over the personal folders. Read-only;
/// every copy is Protected; the keep-suggestion is a recommendation only.
/// `min_size_bytes` defaults to 1 MB.
#[tauri::command]
pub async fn duplicate_report(
    state: tauri::State<'_, SessionState>,
    min_size_bytes: Option<u64>,
    root: Option<String>,
) -> Result<crate::models::DuplicateReport, String> {
    use crate::scanners::duplicates::{build, build_with, DupOptions, DupRoot, DEFAULT_MIN_SIZE};
    let root = report_root(root.as_deref())?;
    // Phase 14: never below 64 KB — tiny files are noise and cost a hash each.
    let min_size_bytes = min_size_bytes.map(|m| m.max(64 * 1024));
    run_report(&state, "duplicates", move |cancel| {
        let ctx = report_ctx(cancel);
        match root {
            None => build(&ctx, min_size_bytes),
            Some((label, path)) => {
                let opts = DupOptions { min_size: min_size_bytes.unwrap_or(DEFAULT_MIN_SIZE), ..Default::default() };
                build_with(&ctx, &[DupRoot { label, path }], &opts)
            }
        }
    })
    .await
}

/// Phase 7: informational photos + media report over ~/Pictures,
/// ~/Movies (Videos on Windows) and ~/Downloads. Read-only, stat-only;
/// produces no cleanup candidates.
#[tauri::command]
pub async fn media_report(
    state: tauri::State<'_, SessionState>,
    root: Option<String>,
) -> Result<crate::models::MediaReport, String> {
    use crate::scanners::photo_library::{build, build_with_roots, MediaRoot};
    let root = report_root(root.as_deref())?;
    run_report(&state, "media", move |cancel| {
        let ctx = report_ctx(cancel);
        match root {
            None => build(&ctx),
            Some((label, path)) => build_with_roots(&ctx, &[MediaRoot { label, path }]),
        }
    })
    .await
}

#[tauri::command]
pub async fn messaging_report(
    state: tauri::State<'_, SessionState>,
) -> Result<crate::models::MessagingReport, String> {
    run_report(&state, "messaging", move |cancel| crate::scanners::messaging_apps::build(&report_ctx(cancel))).await
}

#[tauri::command]
pub async fn whatsapp_report(
    state: tauri::State<'_, SessionState>,
) -> Result<crate::models::WhatsAppReport, String> {
    run_report(&state, "whatsapp", move |cancel| crate::scanners::whatsapp_analyzer::build(&report_ctx(cancel))).await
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
pub(crate) fn open_url(url: &str) -> std::io::Result<()> {
    std::process::Command::new("open").arg(url).spawn().map(|_| ())
}
#[cfg(target_os = "windows")]
pub(crate) fn open_url(url: &str) -> std::io::Result<()> {
    std::process::Command::new("cmd")
        .args(["/C", "start", "", url])
        .spawn()
        .map(|_| ())
}
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub(crate) fn open_url(_url: &str) -> std::io::Result<()> {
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
    // v3.1: for the update center's compatibility check and the About box.
    if let Some(v) = sysinfo::System::os_version() {
        m.insert("os_version".into(), v);
    }
    if let Some(v) = sysinfo::System::long_os_version() {
        m.insert("os_name".into(), v);
    }
    m.insert("cpu_count".into(), crate::discovery::available_threads().to_string());
    m.insert("min_macos".into(), "12.0".into());
    m
}

// ─── v3.1.1: install location (updates fail from a read-only copy) ─

#[tauri::command]
pub async fn install_location() -> crate::install_location::InstallLocation {
    crate::install_location::current(&platform::home())
}

/// Copy the app into Applications and reopen it from there, then quit this
/// (read-only) copy. Only from the main window, only on a click.
#[tauri::command]
pub async fn move_to_applications(app: tauri::AppHandle, window: tauri::WebviewWindow) -> Result<String, String> {
    if window.label() != "main" {
        return Err("Only the main window can do this.".into());
    }
    #[cfg(target_os = "macos")]
    {
        let home = platform::home();
        let dest = tokio::task::spawn_blocking(move || crate::install_location::move_to_applications(&home))
            .await
            .map_err(|e| e.to_string())??;
        std::process::Command::new("/usr/bin/open")
            .arg("-n")
            .arg(&dest)
            .spawn()
            .map_err(|e| format!("Copied to {}, but couldn't reopen it: {}. Open it from there.", dest.display(), e))?;
        let out = dest.to_string_lossy().into_owned();
        let handle = app.clone();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(800));
            handle.exit(0);
        });
        Ok(out)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = app;
        Err("Only needed on macOS.".into())
    }
}

// ─── v3.1: Storage intelligence, pause/resume, drill-down ─────────

pub(crate) fn require_main_window(window: &tauri::WebviewWindow) -> Result<(), String> {
    if window.label() == "main" {
        Ok(())
    } else {
        Err("Cleanup can only be started from the main Mac Cleaner window.".into())
    }
}

/// Pause flags (by task) and the last scan's folder sizes for drill-down.
#[derive(Default)]
pub struct DiscoveryState {
    pauses: Mutex<HashMap<String, Arc<AtomicBool>>>,
    index: Mutex<crate::discovery::DirIndex>,
    apps: Mutex<Option<Arc<crate::discovery::attribution::AppIndex>>>,
    /// v4: the last finished storage report, for the assistant.
    pub last: Mutex<Option<Arc<StorageIntelligenceReport>>>,
}

impl DiscoveryState {
    pub fn begin_pause(&self, task: &str) -> Arc<AtomicBool> {
        let f = Arc::new(AtomicBool::new(false));
        if let Ok(mut m) = self.pauses.lock() {
            m.insert(task.to_string(), f.clone());
        }
        f
    }
    pub fn end_pause(&self, task: &str) {
        if let Ok(mut m) = self.pauses.lock() {
            m.remove(task);
        }
    }
    pub fn set_pause(&self, task: &str, paused: bool) -> bool {
        match self.pauses.lock().ok().and_then(|m| m.get(task).cloned()) {
            Some(f) => {
                f.store(paused, Ordering::Relaxed);
                true
            }
            None => false,
        }
    }
    pub fn is_paused(&self, task: &str) -> bool {
        self.pauses.lock().ok().and_then(|m| m.get(task).map(|f| f.load(Ordering::Relaxed))).unwrap_or(false)
    }
    /// Keep a finished storage report and add it to the growth history.
    pub fn remember(&self, r: &StorageIntelligenceReport, history: &HistoryState) {
        if r.cancelled {
            return;
        }
        if let Some(s) = snapshot_of(r, &self.index.lock().map(|g| g.clone()).unwrap_or_default()) {
            let _ = history.with(|h| h.add_snapshot(&s, chrono::Utc::now()).map_err(|e| e.to_string()));
        }
        if let Ok(mut g) = self.last.lock() {
            *g = Some(Arc::new(r.clone()));
        }
    }
    pub fn set_index(&self, ix: crate::discovery::DirIndex) {
        if let Ok(mut g) = self.index.lock() {
            *g = ix;
        }
    }
}

/// What is kept of a storage scan to show growth later: folders of 20 MB
/// and more. Scans of one chosen folder are not comparable and not kept.
pub fn snapshot_of(r: &StorageIntelligenceReport, index: &crate::discovery::DirIndex) -> Option<crate::history::SnapshotInput> {
    let scope = match r.scope {
        DiscoveryScope::Deep => "deep",
        DiscoveryScope::FullSystem => "full",
        _ => return None,
    };
    let mut dirs: Vec<&DiscoveredDir> = index.0.values().filter(|d| d.allocated_bytes >= 20 * 1024 * 1024 && d.depth > 0).collect();
    dirs.sort_by_key(|d| std::cmp::Reverse(d.allocated_bytes));
    dirs.truncate(3000);
    Some(crate::history::SnapshotInput {
        scope: scope.into(),
        complete: r.coverage_complete,
        measured: r.overview.measured_bytes as i64,
        used: r.overview.used_bytes as i64,
        capacity: r.overview.capacity_bytes as i64,
        dirs: dirs.iter().map(|d| (d.path.clone(), d.allocated_bytes as i64, !d.incomplete && !d.permission_denied)).collect(),
        categories: r.categories.iter().map(|c| (c.label.clone(), c.allocated_bytes as i64)).collect(),
    })
}

/// Emits `mc:discovery-progress` a few times a second and notable
/// `mc:discovery-event`s (rate-limited), from the walker's live counters.
pub struct EmitterHandle {
    done: Arc<AtomicBool>,
    join: tokio::task::JoinHandle<()>,
}

impl EmitterHandle {
    pub async fn finish(self) {
        self.done.store(true, Ordering::Relaxed);
        let _ = self.join.await;
    }
}

pub fn spawn_discovery_emitter(
    app: tauri::AppHandle,
    task: &'static str,
    live: Arc<crate::discovery::walker::Live>,
    pause: Arc<AtomicBool>,
    scope: DiscoveryScope,
    performance: PerformanceMode,
) -> EmitterHandle {
    let done = Arc::new(AtomicBool::new(false));
    let d = done.clone();
    let join = tokio::spawn(async move {
        let started = std::time::Instant::now();
        let home = platform::home();
        let vols = crate::discovery::volumes::list_volumes();
        let target = crate::discovery::target_bytes(scope, &vols, &home);
        let on_battery = crate::discovery::volumes::on_battery();
        let threads = crate::discovery::threads_for(performance, on_battery) as u32;
        let mut tick: u64 = 0;
        loop {
            let finished = d.load(Ordering::Relaxed);
            let p = crate::discovery::progress_snapshot(task, &live, started, target, pause.load(Ordering::Relaxed), threads, on_battery, finished);
            let _ = app.emit("mc:discovery-progress", &p);
            // At most one notable event per kind every ~1.2 s.
            if tick % 4 == 0 || finished {
                let mut seen = std::collections::HashSet::new();
                for e in live.drain_events() {
                    if seen.insert(e.kind.clone()) {
                        let _ = app.emit("mc:discovery-event", &e);
                    }
                }
            }
            if finished {
                break;
            }
            tick += 1;
            tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        }
    });
    EmitterHandle { done, join }
}

/// The storage map: every readable folder of the chosen scope, measured,
/// classified and attributed. Stoppable (`cancel_task("intelligence")`),
/// pausable (`pause_task` / `resume_task`). A stopped run returns its
/// partial report marked `cancelled` and never "complete".
#[tauri::command]
pub async fn storage_intelligence(
    app: tauri::AppHandle,
    state: tauri::State<'_, SessionState>,
    dstate: tauri::State<'_, DiscoveryState>,
    history: tauri::State<'_, HistoryState>,
    req: DiscoveryRequest,
) -> Result<StorageIntelligenceReport, String> {
    let root = match (req.scope, req.root.as_deref()) {
        (DiscoveryScope::Custom, None) => return Err("Choose a folder or drive to map.".into()),
        (DiscoveryScope::Custom, Some(p)) => Some(crate::scanners::storage_explorer::validate_scan_root(ScanMode::CustomFolder, p)?),
        _ => None,
    };
    let cancel = state.tasks.begin("intelligence");
    let pause = dstate.begin_pause("intelligence");
    let live = Arc::new(crate::discovery::walker::Live::default());
    let ctl = crate::discovery::walker::Control { cancel: cancel.clone(), pause: pause.clone(), throttle: None };
    let emitter = spawn_discovery_emitter(app.clone(), "intelligence", live.clone(), pause, req.scope, req.performance);
    let live2 = live.clone();
    let out = tokio::task::spawn_blocking(move || {
        let home = platform::home();
        crate::discovery::run(&req, root, &ctl, &live2, &home)
    })
    .await
    .map_err(|e| format!("storage scan failed: {}", e));
    emitter.finish().await;
    state.tasks.finish("intelligence", &cancel);
    dstate.end_pause("intelligence");
    let out = out?;
    dstate.set_index(out.index.clone());
    dstate.remember(&out.report, &history);
    Ok(out.report)
}

/// Pause / resume a running storage walk ("intelligence" or "scan").
#[tauri::command]
pub async fn pause_task(dstate: tauri::State<'_, DiscoveryState>, task: String) -> Result<bool, String> {
    Ok(dstate.set_pause(&task, true))
}

#[tauri::command]
pub async fn resume_task(dstate: tauri::State<'_, DiscoveryState>, task: String) -> Result<bool, String> {
    Ok(dstate.set_pause(&task, false))
}

#[tauri::command]
pub async fn task_paused(dstate: tauri::State<'_, DiscoveryState>, task: String) -> Result<bool, String> {
    Ok(dstate.is_paused(&task))
}

/// Mounted volumes with capacity / used / available.
#[tauri::command]
pub async fn volumes_report() -> Vec<VolumeInfo> {
    tokio::task::spawn_blocking(crate::discovery::volumes::list_volumes).await.unwrap_or_default()
}

/// Stat-only listing of one folder for the storage map drill-down.
#[tauri::command]
pub async fn list_folder(dstate: tauri::State<'_, DiscoveryState>, path: String) -> Result<FolderListing, String> {
    let p = std::path::Path::new(&path);
    if !p.is_absolute() {
        return Err("Path must be absolute.".into());
    }
    let canon = std::fs::canonicalize(p).map_err(|e| format!("{} can't be opened: {}", path, e))?;
    if !canon.is_dir() {
        return Err(format!("{} is not a folder.", canon.display()));
    }
    let index = dstate.index.lock().map(|g| g.clone()).unwrap_or_default();
    let apps = {
        let cached = dstate.apps.lock().ok().and_then(|g| g.clone());
        match cached {
            Some(a) => a,
            None => {
                let home = platform::home();
                let a = tokio::task::spawn_blocking(move || {
                    let roots = crate::discovery::attribution::app_roots(&home);
                    Arc::new(crate::discovery::attribution::AppIndex::new(crate::discovery::attribution::discover_apps(&roots, &|| false)))
                })
                .await
                .map_err(|e| e.to_string())?;
                if let Ok(mut g) = dstate.apps.lock() {
                    *g = Some(a.clone());
                }
                a
            }
        }
    };
    tokio::task::spawn_blocking(move || crate::discovery::list_folder(&canon, &index, &platform::home(), Some(apps)))
        .await
        .map_err(|e| e.to_string())?
}

// ─── v3.1: MacBot desktop companion window ────────────────────────

/// Show the optional desktop companion: a small, transparent, borderless
/// window that only draws MacBot. It never captures the screen, reads other
/// windows, or asks for Screen Recording / Accessibility permission.
#[tauri::command]
pub async fn companion_show(app: tauri::AppHandle, always_on_top: Option<bool>, all_spaces: Option<bool>) -> Result<(), String> {
    use tauri::Manager;
    if let Some(w) = app.get_webview_window("companion") {
        let _ = w.set_always_on_top(always_on_top.unwrap_or(true));
        let _ = w.set_visible_on_all_workspaces(all_spaces.unwrap_or(false));
        return w.show().map_err(|e| e.to_string());
    }
    tauri::WebviewWindowBuilder::new(&app, "companion", tauri::WebviewUrl::App("companion.html".into()))
        .title("MacBot")
        .inner_size(190.0, 210.0)
        .resizable(false)
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .always_on_top(always_on_top.unwrap_or(true))
        .visible_on_all_workspaces(all_spaces.unwrap_or(false))
        .skip_taskbar(true)
        .focused(false)
        .build()
        .map(|_| ())
        .map_err(|e| format!("Couldn't open the MacBot companion: {}", e))
}

#[tauri::command]
pub async fn companion_hide(app: tauri::AppHandle) -> Result<(), String> {
    use tauri::Manager;
    if let Some(w) = app.get_webview_window("companion") {
        w.close().map_err(|e| e.to_string())?;
    }
    Ok(())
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

    #[test]
    fn report_root_is_validated_like_a_folder_scan() {
        assert!(report_root(None).unwrap().is_none(), "no root = personal folders");
        let dir = std::env::temp_dir().join(format!("mc-root-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (label, path) = report_root(Some(dir.to_str().unwrap())).unwrap().unwrap();
        assert_eq!(path, dir.canonicalize().unwrap());
        assert!(label.starts_with("mc-root-"));
        let file = dir.join("f.txt");
        std::fs::write(&file, b"x").unwrap();
        assert!(report_root(Some(file.to_str().unwrap())).is_err(), "a file is not a folder");
        assert!(report_root(Some("/definitely/not/here")).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

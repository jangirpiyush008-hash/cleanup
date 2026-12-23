// v4 IPC: history, settings, apps, developer, performance, maintenance,
// automation, assistant. Reports run as cancellable tasks like the older
// ones. Nothing here removes files: lists that can be cleaned are kept in
// SessionState, and the one `cleanup` command acts on them.

use crate::commands::{load_rules, report_ctx, report_root, require_main_window, run_report, DiscoveryState, SessionState};
use crate::engine::CandidateSet;
use crate::history::*;
use crate::models::*;
use crate::safety::authorize::CleanupScope;
use crate::safety::rules::ProtectionRules;
use crate::{app_manager, assistant, automation, developer, maintenance, performance};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use tauri::{Manager, State};

/// Results the assistant can answer from, and which images may be previewed.
#[derive(Default)]
pub struct Cache {
    apps: Mutex<Option<Vec<app_manager::AppEntry>>>,
    dev: Mutex<Option<Vec<developer::ToolUsage>>>,
    previews: Mutex<HashSet<String>>,
}

impl Cache {
    pub fn allow_previews(&self, paths: impl Iterator<Item = String>) {
        if let Ok(mut g) = self.previews.lock() {
            if g.len() > 50_000 {
                g.clear();
            }
            g.extend(paths);
        }
    }
}

/// A selectable list as the UI sees it.
#[derive(Serialize)]
pub struct SetView {
    pub session_id: String,
    pub title: String,
    pub items: Vec<ScanItem>,
}

fn keep(state: &SessionState, set: CandidateSet) -> SetView {
    let v = SetView { session_id: set.session_id.clone(), title: set.title.clone(), items: set.items.clone() };
    state.keep_set(set);
    v
}

fn folders(history: &HistoryState, key: &str) -> Vec<PathBuf> {
    history.with(|h| h.setting::<Vec<String>>(key)).unwrap_or_default().into_iter().map(PathBuf::from).collect()
}

fn e2s<T>(r: rusqlite::Result<T>) -> Result<T, String> {
    r.map_err(|e| e.to_string())
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Result<T, String> {
    tokio::task::spawn_blocking(f).await.map_err(|e| e.to_string())
}

// ─── History ──────────────────────────────────────────────────────

#[tauri::command]
pub async fn history_sessions(history: State<'_, HistoryState>, limit: Option<i64>) -> Result<Vec<OpSession>, String> {
    history.with(|h| e2s(h.sessions(limit.unwrap_or(100).clamp(1, 1000))))
}

#[tauri::command]
pub async fn history_items(history: State<'_, HistoryState>, session: String) -> Result<Vec<OpItem>, String> {
    history.with(|h| e2s(h.items(&session)))
}

/// Put one item back from the Trash. The store verifies it is the same
/// object and never overwrites what now sits at the original place.
#[tauri::command]
pub async fn history_restore(window: tauri::WebviewWindow, history: State<'_, HistoryState>, item: i64) -> Result<OpItem, String> {
    require_main_window(&window)?;
    history.with(|h| h.restore(item))
}

#[tauri::command]
pub async fn history_totals(history: State<'_, HistoryState>) -> Result<HistoryTotals, String> {
    history.with(|h| e2s(h.totals()))
}

#[tauri::command]
pub async fn history_clear(window: tauri::WebviewWindow, history: State<'_, HistoryState>, what: String) -> Result<(), String> {
    require_main_window(&window)?;
    history.with(|h| match what.as_str() {
        "operations" => e2s(h.clear_operations()),
        "snapshots" => e2s(h.clear_snapshots()),
        _ => Err("Unknown history.".into()),
    })
}

#[tauri::command]
pub async fn storage_growth(history: State<'_, HistoryState>, min_days: Option<i64>) -> Result<GrowthReport, String> {
    history.with(|h| e2s(h.growth(min_days.unwrap_or(1).clamp(0, 400))))
}

// ─── Settings ─────────────────────────────────────────────────────

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub rules: ProtectionRules,
    /// Extra folders App Manager looks in.
    pub app_folders: Vec<String>,
    /// Extra folders Developer Center looks in.
    pub project_folders: Vec<String>,
}

#[tauri::command]
pub async fn settings_get(history: State<'_, HistoryState>) -> Result<Settings, String> {
    history.with(|h| Ok(Settings { rules: h.setting("rules")?, app_folders: h.setting("app_folders")?, project_folders: h.setting("project_folders")? }))
}

fn existing_folders(v: Vec<String>) -> Result<Vec<String>, String> {
    let mut out: Vec<String> = Vec::new();
    for p in v {
        let p = p.trim().to_string();
        if !Path::new(&p).is_absolute() || !Path::new(&p).is_dir() {
            return Err(format!("\"{}\" is not a folder.", p));
        }
        if !out.contains(&p) {
            out.push(p);
        }
    }
    Ok(out)
}

#[tauri::command]
pub async fn settings_set(window: tauri::WebviewWindow, state: State<'_, SessionState>, history: State<'_, HistoryState>, settings: Settings) -> Result<Settings, String> {
    require_main_window(&window)?;
    let s = Settings { rules: settings.rules.sanitized()?, app_folders: existing_folders(settings.app_folders)?, project_folders: existing_folders(settings.project_folders)? };
    history.with(|h| {
        h.set_setting("rules", &s.rules)?;
        h.set_setting("app_folders", &s.app_folders)?;
        h.set_setting("project_folders", &s.project_folders)
    })?;
    // Lists on screen show the new rules at once. Cleanup reads the rules
    // itself, so this is for display only.
    if let Ok(mut g) = state.last_report.lock() {
        if let Some(r) = g.as_mut() {
            for i in &mut r.items {
                let refusal = crate::safety::authorize::Authorizer::static_refusal(&s.rules, &CleanupScope::Standard, i);
                i.eligible = refusal.is_none() && i.fingerprint.is_some();
                i.skip_reason = refusal;
            }
        }
    }
    Ok(s)
}

// ─── App Manager ──────────────────────────────────────────────────

#[tauri::command]
pub async fn app_list(state: State<'_, SessionState>, cache: State<'_, Cache>, history: State<'_, HistoryState>) -> Result<app_manager::AppList, String> {
    let extra = folders(&history, "app_folders");
    let l = run_report(&state, "apps", move |c| app_manager::list(&report_ctx(c), &extra)).await?;
    if let Ok(mut g) = cache.apps.lock() {
        *g = Some(l.apps.clone());
    }
    Ok(l)
}

#[tauri::command]
pub async fn app_details(cache: State<'_, Cache>, path: String) -> Result<app_manager::Signature, String> {
    let known = cache.apps.lock().map_or(false, |g| g.iter().flatten().any(|a| a.path == path));
    if !known {
        return Err("That app is not in the list.".into());
    }
    blocking(move || app_manager::signature(Path::new(&path))).await
}

#[tauri::command]
pub async fn uninstall_plan(state: State<'_, SessionState>, history: State<'_, HistoryState>, path: String) -> Result<SetView, String> {
    let rules = load_rules(&history)?;
    let extra = folders(&history, "app_folders");
    let set = run_report(&state, "uninstall", move |_| app_manager::uninstall_plan(Path::new(&path), &rules, &extra)).await??;
    Ok(keep(&state, set))
}

#[tauri::command]
pub async fn homebrew_outdated() -> Result<Vec<(String, String, String)>, String> {
    blocking(app_manager::homebrew_outdated).await?
}

// ─── Duplicates ───────────────────────────────────────────────────

#[derive(Serialize)]
pub struct DuplicateReview {
    pub report: DuplicateReport,
    pub set: SetView,
}

/// Duplicate files as a list to choose from. Nothing is preselected. A copy
/// can go only while another verified identical copy stays; that is checked
/// for the selection, and again byte by byte before each move.
#[tauri::command]
pub async fn duplicate_review(state: State<'_, SessionState>, cache: State<'_, Cache>, history: State<'_, HistoryState>, min_size_bytes: Option<u64>, root: Option<String>) -> Result<DuplicateReview, String> {
    use crate::scanners::duplicates::{build, build_with, DupOptions, DupRoot, DEFAULT_MIN_SIZE};
    let rules = load_rules(&history)?;
    let root = report_root(root.as_deref())?;
    let min = min_size_bytes.map(|m| m.max(64 * 1024));
    let (report, set) = run_report(&state, "duplicates", move |cancel| {
        let ctx = report_ctx(cancel);
        let r = match root {
            None => build(&ctx, min),
            Some((label, path)) => build_with(&ctx, &[DupRoot { label, path }], &DupOptions { min_size: min.unwrap_or(DEFAULT_MIN_SIZE), ..Default::default() }),
        };
        let s = duplicate_set(&r, &rules);
        (r, s)
    })
    .await?;
    cache.allow_previews(report.groups.iter().flat_map(|g| g.files.iter().map(|f| f.path.clone())));
    Ok(DuplicateReview { report, set: keep(&state, set) })
}

pub fn duplicate_set(r: &DuplicateReport, rules: &ProtectionRules) -> CandidateSet {
    let mut groups = HashMap::new();
    let mut items = Vec::new();
    // Groups share a SHA-256. The byte-for-byte check comes from the
    // authorizer, right before a move, when it counts.
    for g in &r.groups {
        let paths: Vec<String> = g.files.iter().map(|f| f.path.clone()).collect();
        for f in &g.files {
            groups.insert(f.path.clone(), paths.clone());
            let name = Path::new(&f.path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let mut i = ScanItem::new(f.path.clone(), f.size_bytes, name, Category::Duplicate, RiskLevel::Review, "An identical copy of this file exists.", "Goes to the Trash. You can put it back from History.", None);
            i.scanner = "Duplicate Finder".into();
            items.push(i);
        }
    }
    let mut set = CandidateSet { session_id: uuid::Uuid::new_v4().to_string(), scope: CleanupScope::Duplicates { groups }, title: "Duplicate files".into(), items };
    crate::engine::prepare(&mut set, rules, true);
    // With another hard link elsewhere, removing this name frees nothing.
    let linked: HashSet<&str> = r.groups.iter().flat_map(|g| &g.files).filter(|f| !f.hard_link_aliases.is_empty()).map(|f| f.path.as_str()).collect();
    for i in &mut set.items {
        if linked.contains(i.path.as_str()) {
            i.eligible = false;
            i.skip_reason = Some("The same file also has another name on this disk, so removing this one frees nothing.".into());
        }
    }
    set
}

#[derive(Serialize)]
pub struct SimilarReview {
    pub report: NearDuplicateReport,
    pub set: SetView,
    /// item id → ids of the photos that directly look like it.
    pub peers: HashMap<String, Vec<String>>,
}

/// Similar photos as a list to choose from. Nothing is preselected, and a
/// photo can go only while one that looks like it stays unchanged.
#[tauri::command]
pub async fn similar_review(state: State<'_, SessionState>, cache: State<'_, Cache>, history: State<'_, HistoryState>, threshold: Option<u32>, root: Option<String>) -> Result<SimilarReview, String> {
    use crate::scanners::near_duplicates::{build, build_with, NearOptions, NearRoot, DEFAULT_THRESHOLD};
    let rules = load_rules(&history)?;
    let root = report_root(root.as_deref())?;
    let (report, (set, peers)) = run_report(&state, "near", move |cancel| {
        let ctx = report_ctx(cancel);
        let r = match root {
            None => build(&ctx, threshold),
            Some((label, path)) => build_with(&ctx, &[NearRoot { label, path }], &NearOptions { threshold: threshold.unwrap_or(DEFAULT_THRESHOLD).min(16), ..Default::default() }),
        };
        let s = similar_set(&r, &rules);
        (r, s)
    })
    .await?;
    cache.allow_previews(report.groups.iter().flat_map(|g| g.files.iter().map(|f| f.path.clone())));
    Ok(SimilarReview { report, set: keep(&state, set), peers })
}

pub fn similar_set(r: &NearDuplicateReport, rules: &ProtectionRules) -> (CandidateSet, HashMap<String, Vec<String>>) {
    use crate::safety::authorize::Peer;
    use crate::scanners::near_duplicates::alike;
    let (mut peers, mut ids, mut items) = (HashMap::new(), HashMap::new(), Vec::new());
    for g in &r.groups {
        let now: HashMap<&str, Peer> = g.files.iter().filter_map(|f| Some((f.path.as_str(), Peer::capture(&f.path)?))).collect();
        for f in &g.files {
            let like: Vec<Peer> = g.files.iter().filter(|o| o.path != f.path && alike(f, o, r.threshold)).filter_map(|o| now.get(o.path.as_str()).cloned()).collect();
            peers.insert(f.path.clone(), like);
            let name = Path::new(&f.path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let mut i = ScanItem::new(f.path.clone(), f.size_bytes, name, Category::Duplicate, RiskLevel::Review, "Looks like another photo, but is not the same file. Compare them before you choose.", "Goes to the Trash. You can put it back from History.", None);
            i.scanner = "Similar photos".into();
            ids.insert(f.path.clone(), i.id.clone());
            items.push(i);
        }
    }
    let by_id = peers.iter().filter_map(|(p, l)| Some((ids.get(p)?.clone(), l.iter().filter_map(|x| ids.get(&x.path).cloned()).collect()))).collect();
    let mut set = CandidateSet { session_id: uuid::Uuid::new_v4().to_string(), scope: CleanupScope::SimilarPhotos { peers }, title: "Similar photos".into(), items };
    crate::engine::prepare(&mut set, rules, true);
    (set, by_id)
}

/// A small preview of one image from the duplicate results. Raw JPEG bytes.
#[tauri::command]
pub async fn image_preview(cache: State<'_, Cache>, path: String) -> Result<tauri::ipc::Response, String> {
    if !cache.previews.lock().map_or(false, |g| g.contains(&path)) {
        return Err("Not part of the results.".into());
    }
    let b = blocking(move || crate::scanners::near_duplicates::preview_jpeg(Path::new(&path), 360)).await?;
    b.map(tauri::ipc::Response::new).ok_or_else(|| "No preview for this file.".into())
}

// ─── Developer Center ─────────────────────────────────────────────

#[tauri::command]
pub async fn developer_usage(state: State<'_, SessionState>, cache: State<'_, Cache>) -> Result<Vec<developer::ToolUsage>, String> {
    let v = run_report(&state, "developer", |c| developer::usage(&report_ctx(c), &crate::platform::home())).await?;
    if let Ok(mut g) = cache.dev.lock() {
        *g = Some(v.clone());
    }
    Ok(v)
}

#[derive(Serialize)]
pub struct Artifacts {
    pub folders: Vec<String>,
    pub set: SetView,
}

#[tauri::command]
pub async fn developer_artifacts(state: State<'_, SessionState>, history: State<'_, HistoryState>) -> Result<Artifacts, String> {
    let rules = load_rules(&history)?;
    let extra = folders(&history, "project_folders");
    let (roots, set) = run_report(&state, "artifacts", move |c| {
        let mut roots = developer::default_roots(&crate::platform::home());
        roots.extend(extra);
        let set = developer::artifact_set(&report_ctx(c), &roots, &rules);
        (roots, set)
    })
    .await?;
    Ok(Artifacts { folders: roots.iter().map(|r| r.to_string_lossy().into_owned()).collect(), set: keep(&state, set) })
}

#[derive(Serialize)]
pub struct Services {
    pub docker: developer::DockerReport,
    pub simulators: developer::SimulatorReport,
}

#[tauri::command]
pub async fn developer_services() -> Result<Services, String> {
    blocking(|| {
        let (docker, simulators) = rayon::join(developer::docker, || developer::simulators(&crate::platform::home()));
        Services { docker, simulators }
    })
    .await
}

// ─── Performance, maintenance, automation ─────────────────────────

#[tauri::command]
pub async fn performance_sample(app: tauri::AppHandle) -> Result<performance::Sample, String> {
    blocking(move || app.state::<performance::Sampler>().sample()).await
}

#[tauri::command]
pub async fn drive_health() -> Result<Option<crate::security::DriveHealth>, String> {
    blocking(crate::security::drive_health).await
}

#[tauri::command]
pub async fn security_report() -> Result<crate::security::SecurityReport, String> {
    blocking(crate::security::report).await
}

#[tauri::command]
pub async fn security_open_settings(id: String) -> Result<(), String> {
    let link = crate::security::settings_link(&id).ok_or("Unknown settings page.")?;
    crate::commands::open_url(link).map_err(|e| format!("Could not open settings: {}", e))
}

/// Switch the checks that run while MacBot is closed on or off.
#[tauri::command]
pub async fn background_set(window: tauri::WebviewWindow, history: State<'_, HistoryState>, on: bool) -> Result<AutomationView, String> {
    require_main_window(&window)?;
    blocking(move || crate::background::set(&crate::platform::home(), on)).await??;
    automation_status(history).await
}

#[tauri::command]
pub async fn maintenance_catalog(app: tauri::AppHandle) -> Result<Vec<maintenance::Task>, String> {
    blocking(move || maintenance::catalog(&app.state::<HistoryState>())).await
}

#[tauri::command]
pub async fn maintenance_run(app: tauri::AppHandle, window: tauri::WebviewWindow, id: String, confirmed: String) -> Result<maintenance::TaskResult, String> {
    require_main_window(&window)?;
    blocking(move || {
        let h = app.state::<HistoryState>();
        let rules = load_rules(&h)?;
        maintenance::run(&id, &confirmed, &h, &rules)
    })
    .await?
}

#[derive(Serialize)]
pub struct AutomationView {
    pub settings: automation::Automation,
    pub tasks: Vec<automation::TaskStatus>,
    pub notices: Vec<Notice>,
    pub background: crate::background::Status,
}

#[tauri::command]
pub async fn automation_status(history: State<'_, HistoryState>) -> Result<AutomationView, String> {
    let (settings, runs) = automation::read(&history)?;
    Ok(AutomationView { tasks: automation::status(&settings, &runs), notices: history.with(|h| e2s(h.notices(50)))?, settings, background: crate::background::status(&crate::platform::home()) })
}

#[tauri::command]
pub async fn automation_set(window: tauri::WebviewWindow, history: State<'_, HistoryState>, settings: automation::Automation) -> Result<AutomationView, String> {
    require_main_window(&window)?;
    let s = settings.sanitized();
    let (old, mut runs) = automation::read(&history)?;
    // A reminder or a large check starts counting when it is switched on.
    let now = chrono::Utc::now().timestamp();
    let was: HashSet<String> = automation::status(&old, &runs).into_iter().filter(|t| t.enabled).map(|t| t.id).collect();
    for t in automation::status(&s, &runs.clone()) {
        if t.enabled && !was.contains(&t.id) && t.id != "disk-space" {
            runs.insert(t.id, now);
        }
    }
    history.with(|h| {
        h.set_setting("automation", &s)?;
        h.set_setting("automation.runs", &runs)
    })?;
    automation_status(history).await
}

#[tauri::command]
pub async fn automation_seen(history: State<'_, HistoryState>) -> Result<(), String> {
    history.with(|h| e2s(h.mark_notices_seen()))
}

// ─── Assistant ────────────────────────────────────────────────────

/// Interpret and answer. Reads only; see assistant.rs.
#[tauri::command]
pub async fn assistant_ask(app: tauri::AppHandle, text: String, selected: Option<usize>) -> Result<assistant::Answer, String> {
    let Some(op) = assistant::interpret(&text) else { return Ok(assistant::unknown()) };
    blocking(move || {
        use assistant::Op;
        let (st, ds, cache, hist) = (app.state::<SessionState>(), app.state::<DiscoveryState>(), app.state::<Cache>(), app.state::<HistoryState>());
        let scan = st.last_report.lock().ok().and_then(|g| g.clone());
        let storage = ds.last.lock().ok().and_then(|g| g.clone());
        let apps = cache.apps.lock().ok().and_then(|g| g.clone());
        let dev = cache.dev.lock().ok().and_then(|g| g.clone());
        let facts = assistant::Facts {
            scan: scan.as_ref(),
            storage: storage.as_deref(),
            apps: apps.as_deref(),
            dev: dev.as_deref(),
            docker: (op == Op::DockerArtifacts).then(developer::docker),
            perf: matches!(op, Op::WhySlow | Op::MemoryApps).then(|| {
                let s = app.state::<performance::Sampler>();
                let first = s.sample();
                if first.warmed_up {
                    return first;
                }
                std::thread::sleep(std::time::Duration::from_millis(900));
                s.sample()
            }),
            growth: (op == Op::Growth).then(|| hist.with(|h| e2s(h.growth(1))).ok()).flatten(),
            totals: (op == Op::HistorySummary).then(|| hist.with(|h| e2s(h.totals())).ok()).flatten(),
            selected: selected.unwrap_or(0),
        };
        assistant::answer(op, &facts)
    })
    .await
}

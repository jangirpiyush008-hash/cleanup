// v3.1: Universal discovery engine + storage intelligence.
//
//   seeds (by scope, from this Mac's real layout)
//     → walker (bounded-parallel, stat-only, hidden-aware, honest coverage)
//     → classification (category + Safe/Review/Protected/Unclassified)
//     → attribution (installed apps found dynamically, confidence levels)
//     → System Data breakdown, overview, coverage report
//
// Nothing here deletes or opens files. The report is informational; the
// only path to the Trash stays `scan` → `ScanItem` → `DeletionEngine`.

pub mod attribution;
pub mod classify;
pub mod system_data;
pub mod volumes;
pub mod walker;

use crate::models::*;
use attribution::{AppIndex, Attribution};
use classify::{display_path, Classifier, MAC_DATA_VOLUME};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};
use walker::{Control, Live, WalkConfig, Walker};

/// Folder sizes from the last run, keyed by display path, for drill-down.
#[derive(Default, Clone)]
pub struct DirIndex(pub Arc<HashMap<String, DiscoveredDir>>);

pub struct RunOutput {
    pub report: StorageIntelligenceReport,
    pub index: DirIndex,
}

pub fn available_threads() -> usize {
    std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2)
}

/// Bounded thread count for a performance mode. On battery, Balanced
/// behaves like a lighter mode.
pub fn threads_for(perf: PerformanceMode, on_battery: Option<bool>) -> usize {
    let n = available_threads();
    match perf {
        PerformanceMode::LowResource => 1,
        PerformanceMode::Balanced if on_battery == Some(true) => 2.min(n).max(1),
        PerformanceMode::Balanced => (n / 2).clamp(2, 4).min(n).max(1),
        PerformanceMode::Thorough => n.clamp(1, 16),
    }
}

pub struct Seed {
    pub path: PathBuf,
    pub label: String,
}

fn seed(p: PathBuf, label: &str) -> Seed {
    Seed { path: p, label: label.to_string() }
}

/// Where a scan starts, built from this Mac's actual layout. Known
/// locations are starting points; the walk discovers everything below.
pub fn seeds(scope: DiscoveryScope, home: &Path, custom: Option<&Path>, include_external: bool, vols: &[VolumeInfo]) -> Vec<Seed> {
    let tmp = system_data::user_temp_root();
    let mut v = Vec::new();
    match scope {
        DiscoveryScope::Custom => {
            if let Some(r) = custom {
                v.push(seed(r.to_path_buf(), "Chosen folder"));
            }
        }
        DiscoveryScope::Quick => {
            if cfg!(target_os = "macos") {
                v.push(seed(home.join("Library/Caches"), "App caches"));
                v.push(seed(home.join("Library/Logs"), "Logs"));
                v.push(seed(home.join("Library/Developer"), "Developer data"));
                v.push(seed(home.join(".Trash"), "Trash"));
            } else {
                v.push(seed(home.join(".cache"), "Caches"));
                v.push(seed(home.join(".local/share/Trash"), "Trash"));
            }
            v.push(seed(home.join("Downloads"), "Downloads"));
            if let Some(t) = tmp {
                v.push(seed(t, "Temporary files"));
            }
        }
        DiscoveryScope::Deep => {
            v.push(seed(home.to_path_buf(), "Your home folder"));
            if cfg!(target_os = "macos") {
                v.push(seed(PathBuf::from("/Applications"), "Applications"));
                v.push(seed(PathBuf::from("/Library"), "Shared Library"));
                v.push(seed(PathBuf::from("/Users/Shared"), "Shared files"));
                v.push(seed(PathBuf::from("/opt/homebrew"), "Homebrew"));
                v.push(seed(PathBuf::from("/usr/local"), "Command-line tools"));
            }
            if let Some(t) = tmp {
                v.push(seed(t, "Temporary files"));
            }
        }
        DiscoveryScope::FullSystem => {
            if cfg!(target_os = "macos") && Path::new(MAC_DATA_VOLUME).is_dir() {
                v.push(seed(PathBuf::from(MAC_DATA_VOLUME), "Macintosh HD — Data (everything you and your apps store)"));
            } else {
                v.push(seed(PathBuf::from("/"), "Startup disk"));
            }
            if include_external {
                for vol in vols.iter().filter(|x| x.is_external && !x.is_network) {
                    v.push(seed(PathBuf::from(&vol.mount_point), &format!("Volume: {}", vol.name)));
                }
            }
        }
    }
    v
}

fn exclusions(scope: DiscoveryScope) -> Vec<PathBuf> {
    let mut e = Vec::new();
    if scope == DiscoveryScope::FullSystem && !cfg!(target_os = "macos") {
        for p in ["/proc", "/sys", "/dev", "/run"] {
            e.push(PathBuf::from(p));
        }
    }
    if cfg!(target_os = "macos") {
        // Volume-level metadata stores macOS manages and never lets apps read.
        for p in [".Spotlight-V100", ".fseventsd", ".DocumentRevisions-V100", ".MobileBackups", ".PKInstallSandboxManager-SystemSoftware"] {
            e.push(Path::new(MAC_DATA_VOLUME).join(p));
        }
    }
    e
}

pub fn progress_snapshot(
    task: &str,
    live: &Live,
    started: Instant,
    target_bytes: Option<u64>,
    paused: bool,
    threads: u32,
    on_battery: Option<bool>,
    finished: bool,
) -> DiscoveryProgress {
    let counters = live.counters();
    let elapsed = started.elapsed().as_millis() as u64;
    let eta_ms = match target_bytes {
        Some(t) if t > 0 && elapsed > 5_000 && !finished => {
            let done = counters.allocated_bytes as f64 / t as f64;
            if (0.05..0.98).contains(&done) {
                Some(((elapsed as f64) * (1.0 - done) / done) as u64)
            } else {
                None
            }
        }
        _ => None,
    };
    DiscoveryProgress {
        task: task.to_string(),
        phase: live.phase.lock().map(|g| g.clone()).unwrap_or_default(),
        current_dir: live.current.lock().map(|g| g.clone()).unwrap_or_default(),
        counters,
        apps_discovered: live.apps.load(Ordering::Relaxed),
        locations_done: live.locations_done.load(Ordering::Relaxed),
        locations_total: live.locations_total.load(Ordering::Relaxed),
        elapsed_ms: elapsed,
        eta_ms,
        paused,
        on_battery,
        threads,
        finished,
    }
}

/// The volume that holds the user's data (macOS data volume, else the
/// mount containing home).
pub fn primary_volume<'a>(vols: &'a [VolumeInfo], home: &Path) -> Option<&'a VolumeInfo> {
    if let Some(v) = vols.iter().find(|v| v.is_data_volume && v.mount_point == MAC_DATA_VOLUME) {
        return Some(v);
    }
    vols.iter()
        .filter(|v| home.starts_with(&v.mount_point))
        .max_by_key(|v| v.mount_point.len())
}

/// Bytes the scan of `scope` is expected to cover, for an honest ETA.
pub fn target_bytes(scope: DiscoveryScope, vols: &[VolumeInfo], home: &Path) -> Option<u64> {
    match scope {
        DiscoveryScope::FullSystem => primary_volume(vols, home).map(|v| v.used_bytes),
        _ => None,
    }
}

fn running_executables() -> Vec<PathBuf> {
    use sysinfo::{ProcessesToUpdate, System};
    let mut sys = System::new();
    sys.refresh_processes(ProcessesToUpdate::All);
    sys.processes().values().filter_map(|p| p.exe().map(Path::to_path_buf)).collect()
}

/// Run a discovery. Blocking; call from a worker thread.
pub fn run(req: &DiscoveryRequest, custom_root: Option<PathBuf>, ctl: &Control, live: &Live, home: &Path) -> RunOutput {
    let started = Instant::now();
    let on_battery = volumes::on_battery();
    let threads = threads_for(req.performance, on_battery);
    let ctl = Control {
        cancel: ctl.cancel.clone(),
        pause: ctl.pause.clone(),
        throttle: match req.performance {
            PerformanceMode::LowResource => Some(Duration::from_millis(2)),
            _ => None,
        },
    };

    // 1. Applications (dynamic: every .app bundle, Info.plist only).
    live.set_phase("Finding applications");
    live.push_event("module_started", "Applications".into(), 0);
    let cancel_flag = ctl.cancel.clone();
    let apps = attribution::discover_apps(&attribution::app_roots(home), &move || cancel_flag.load(Ordering::Relaxed));
    live.apps.store(apps.len() as u64, Ordering::Relaxed);
    let index = Arc::new(AppIndex::new(apps));

    // 2. Volumes.
    let mut vols = volumes::list_volumes();

    // 3. Walk.
    let cls = Classifier::new(home.to_path_buf(), Some(index.clone()));
    let seeds = seeds(req.scope, home, custom_root.as_deref(), req.include_external, &vols);
    live.locations_total.store(seeds.len() as u64, Ordering::Relaxed);
    let cfg = WalkConfig {
        record_depth: match req.scope {
            DiscoveryScope::FullSystem => 3,
            _ => 2,
        },
        exclusions: exclusions(req.scope),
        ..Default::default()
    };
    let walker = Walker::new(&ctl, live, &cls, cfg);
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .stack_size(16 * 1024 * 1024)
        .thread_name(|i| format!("mc-discovery-{}", i))
        .build();
    let mut locations = Vec::new();
    let mut roots = Vec::new();
    let mut walk_all = || {
        for s in &seeds {
            if ctl.cancelled() {
                locations.push(LocationCoverage {
                    path: display_path(&s.path).to_string_lossy().into_owned(),
                    label: s.label.clone(),
                    status: InspectionStatus::Cancelled,
                    reason: Some("The scan was stopped before reaching it.".into()),
                    fda_may_help: false,
                    logical_bytes: 0,
                    allocated_bytes: 0,
                    file_count: 0,
                    dirs_denied: 0,
                });
                continue;
            }
            live.set_phase(&format!("Measuring {}", s.label));
            live.push_event("module_started", s.label.clone(), 0);
            let path = s.path.canonicalize().unwrap_or_else(|_| s.path.clone());
            let (_, cov, rec) = walker.walk_root(&path, &s.label);
            if let Some(r) = rec {
                roots.push(r);
            }
            locations.push(cov);
            live.locations_done.fetch_add(1, Ordering::Relaxed);
        }
    };
    match &pool {
        Ok(p) => p.install(walk_all),
        Err(_) => walk_all(),
    }
    let cancelled = ctl.cancelled();
    for v in vols.iter_mut() {
        v.walked = seeds.iter().any(|s| {
            let mp = Path::new(&v.mount_point);
            s.path == mp || (v.is_data_volume && s.path == Path::new(MAC_DATA_VOLUME)) || (!cfg!(target_os = "macos") && v.is_root && s.path == Path::new("/"))
        });
    }
    let out = walker.finish();

    // 4. Index of measured folders.
    live.set_phase("Attributing data to apps");
    let mut dirs: HashMap<String, DiscoveredDir> = HashMap::with_capacity(out.recorded.len() + roots.len());
    for d in out.recorded.into_iter().chain(roots.iter().cloned()) {
        dirs.insert(d.path.clone(), d);
    }

    // 5. Application footprints.
    let fps = attribution::footprints(&index, home, &dirs, &running_executables());
    annotate_owners(&mut dirs, &index, home);

    // 6. System Data.
    live.set_phase("Breaking down System Data");
    let system_data = build_system_data(&dirs, home, &ctl);

    // 7. Categories + overview.
    let mut categories: Vec<CategoryTotal> = Vec::new();
    let mut by_safety = [0u64; 4];
    for (i, acc) in out.cats.iter().enumerate() {
        let alloc = acc.allocated.load(Ordering::Relaxed);
        let files = acc.files.load(Ordering::Relaxed);
        let s: Vec<u64> = acc.by_safety.iter().map(|a| a.load(Ordering::Relaxed)).collect();
        for k in 0..4 {
            by_safety[k] += s[k];
        }
        if files == 0 && alloc == 0 {
            continue; // never show an empty category as if data existed
        }
        let cat = StorageCategory::ALL[i];
        categories.push(CategoryTotal {
            category: cat,
            label: cat.label().into(),
            logical_bytes: acc.logical.load(Ordering::Relaxed),
            allocated_bytes: alloc,
            file_count: files,
            safe_bytes: s[0],
            review_bytes: s[1],
            protected_bytes: s[2],
            unclassified_bytes: s[3],
        });
    }
    categories.sort_by(|a, b| b.allocated_bytes.cmp(&a.allocated_bytes));

    let counters = live.counters();
    let primary = primary_volume(&vols, home).cloned();
    let sys_vol = if cfg!(target_os = "macos") {
        vols.iter().find(|v| v.is_root && v.mount_point == "/").map(|v| v.used_bytes)
    } else {
        None
    };
    let (capacity, available) = primary.as_ref().map(|v| (v.total_bytes, v.available_bytes)).unwrap_or((0, 0));
    let used = capacity.saturating_sub(available);
    let measured = counters.allocated_bytes;
    let overview = OverviewTotals {
        capacity_bytes: capacity,
        used_bytes: used,
        available_bytes: available,
        measured_bytes: measured,
        unmeasured_bytes: used.saturating_sub(measured).saturating_sub(sys_vol.unwrap_or(0)),
        safe_bytes: by_safety[0],
        review_bytes: by_safety[1],
        protected_bytes: by_safety[2],
        unclassified_bytes: by_safety[3],
        macos_system_volume_bytes: sys_vol,
    };

    let mut largest_dirs: Vec<DiscoveredDir> = dirs.values().filter(|d| d.depth > 0).cloned().collect();
    largest_dirs.sort_by(|a, b| b.allocated_bytes.cmp(&a.allocated_bytes));
    largest_dirs.truncate(300);

    let mut hidden = out.hidden;
    for h in hidden.iter_mut() {
        h.owner_app = owner_for(&index, home, Path::new(&h.path));
    }

    let mut denied = out.denied;
    let denied_truncated = (denied.len() as u64) < counters.dirs_denied;
    denied.sort_by(|a, b| a.path.cmp(&b.path));

    let coverage_complete = !cancelled
        && counters.dirs_denied == 0
        && counters.excluded_for_safety == 0
        && locations.iter().all(|l| matches!(l.status, InspectionStatus::FullyInspected | InspectionStatus::NotPresent));

    let mut root_view: Vec<DiscoveredDir> = dirs.values().filter(|d| d.depth <= 1).cloned().collect();
    root_view.sort_by(|a, b| b.allocated_bytes.cmp(&a.allocated_bytes));

    let mut notes = vec![
        "Sizes are allocated bytes (what the disk really spends). Logical sizes are shown alongside; they differ for sparse, compressed and cloud-only files.".to_string(),
        "Hard-linked files are counted once; symbolic links are never followed; other volumes are not crossed.".to_string(),
        "Finder and System Settings count purgeable space and snapshots differently, so their numbers will not match exactly.".to_string(),
    ];
    if req.scope != DiscoveryScope::FullSystem {
        notes.push(format!("{} scans part of the disk; \"not measured\" includes everything outside it.", match req.scope {
            DiscoveryScope::Quick => "Quick scan",
            DiscoveryScope::Deep => "Deep scan",
            _ => "This scan",
        }));
    }
    if on_battery == Some(true) && req.performance == PerformanceMode::Balanced {
        notes.push("Running on battery: the scan used fewer threads to save power.".into());
    }
    if counters.cloud_only_files > 0 {
        notes.push(format!("{} cloud-only file(s) are listed by iCloud or a cloud provider but not stored on this Mac.", counters.cloud_only_files));
    }

    let report = StorageIntelligenceReport {
        generated_at: chrono::Utc::now(),
        platform: std::env::consts::OS.into(),
        arch: std::env::consts::ARCH.into(),
        os_version: sysinfo::System::long_os_version(),
        scope: req.scope,
        performance: req.performance,
        threads: threads as u32,
        cancelled,
        coverage_complete,
        elapsed_ms: started.elapsed().as_millis() as u64,
        overview,
        volumes: vols,
        counters,
        categories,
        locations,
        denied,
        denied_truncated,
        largest_dirs,
        file_types: {
            let mut v: Vec<FileTypeTotal> = classify::FILE_KINDS
                .iter()
                .zip(&out.types)
                .filter(|(_, t)| t.1 > 0)
                .map(|(k, t)| FileTypeTotal { kind: k.0.into(), label: k.1.into(), allocated_bytes: t.0, file_count: t.1 })
                .collect();
            v.sort_by_key(|t| std::cmp::Reverse(t.allocated_bytes));
            v
        },
        largest_files: out.largest_files,
        hidden,
        apps: fps.apps,
        shared_app_data: fps.shared,
        unattributed: fps.unattributed,
        system_data,
        roots: root_view,
        notes,
    };
    live.push_event("scan_completed", "Storage scan".into(), report.overview.measured_bytes);
    RunOutput { report, index: DirIndex(Arc::new(dirs)) }
}

/// App that owns `p`, if it sits in a per-app Library folder.
fn owner_for(index: &AppIndex, home: &Path, p: &Path) -> Option<String> {
    for (rel, _) in attribution::APP_DATA_KINDS {
        let base = home.join(rel);
        if let Ok(rest) = p.strip_prefix(&base) {
            let first = rest.components().next()?.as_os_str().to_string_lossy().into_owned();
            return match index.attribute_name(&first) {
                Attribution::App { index: i, .. } => Some(index.apps[i].name.clone()),
                Attribution::Shared { vendor, .. } => Some(format!("Shared ({})", vendor)),
                Attribution::Apple => Some("macOS / Apple".into()),
                _ => None,
            };
        }
    }
    None
}

fn annotate_owners(dirs: &mut HashMap<String, DiscoveredDir>, index: &AppIndex, home: &Path) {
    for d in dirs.values_mut() {
        let p = PathBuf::from(&d.path);
        for (rel, _) in attribution::APP_DATA_KINDS {
            let base = home.join(rel);
            if let Ok(rest) = p.strip_prefix(&base) {
                if let Some(first) = rest.components().next() {
                    match index.attribute_name(&first.as_os_str().to_string_lossy()) {
                        Attribution::App { index: i, confidence, .. } => {
                            d.owner_app = Some(index.apps[i].name.clone());
                            d.attribution_confidence = Some(confidence);
                        }
                        Attribution::Shared { vendor, .. } => {
                            d.owner_app = Some(format!("Shared ({})", vendor));
                            d.attribution_confidence = Some(AttributionConfidence::Medium);
                        }
                        Attribution::Apple => d.owner_app = Some("macOS / Apple".into()),
                        Attribution::Remnant => d.attribution_confidence = Some(AttributionConfidence::Low),
                        Attribution::Unknown => {}
                    }
                }
                break;
            }
        }
    }
}

fn build_system_data(dirs: &HashMap<String, DiscoveredDir>, home: &Path, ctl: &Control) -> Vec<SystemDataEntry> {
    let mut out = Vec::new();
    for def in system_data::DEFS {
        let Some(path) = system_data::resolve(def, home) else { continue };
        let disp = display_path(&path);
        let key = disp.to_string_lossy().into_owned();
        let mut e = SystemDataEntry {
            id: def.id.into(),
            label: def.label.into(),
            path: key.clone(),
            status: InspectionStatus::NotPresent,
            logical_bytes: 0,
            allocated_bytes: 0,
            file_count: 0,
            modified: None,
            component: def.component.into(),
            safety: def.safety,
            cleanup: def.cleanup.into(),
            explanation: def.explanation.into(),
            fda_may_help: false,
        };
        if let Some(d) = dirs.get(&key) {
            e.logical_bytes = d.logical_bytes;
            e.allocated_bytes = d.allocated_bytes;
            e.file_count = d.file_count;
            e.modified = d.modified;
            e.status = if d.permission_denied {
                InspectionStatus::PermissionDenied
            } else if d.incomplete {
                InspectionStatus::PartiallyInspected
            } else {
                InspectionStatus::FullyInspected
            };
        } else if std::fs::symlink_metadata(&path).is_ok() && !ctl.cancelled() {
            // Not covered by this scan's walk: measure it on its own,
            // bounded, without touching the main totals.
            let live = Live::default();
            let cls = Classifier::new(home.to_path_buf(), None);
            let cfg = WalkConfig { record_depth: 0, home_record_depth: 0, max_recorded: 0, top_files: 0, top_hidden: 0, entry_budget: Some(250_000), ..Default::default() };
            let sub = Control { cancel: ctl.cancel.clone(), pause: ctl.pause.clone(), throttle: ctl.throttle };
            let w = Walker::new(&sub, &live, &cls, cfg);
            let (agg, cov, _) = w.walk_root(&path, def.label);
            e.logical_bytes = agg.logical;
            e.allocated_bytes = agg.allocated;
            e.file_count = agg.files;
            e.modified = agg.newest;
            e.status = cov.status;
            e.fda_may_help = cov.fda_may_help;
        }
        if e.status == InspectionStatus::PermissionDenied && !e.fda_may_help {
            let (_, fda) = walker::denial_reason(&path, std::fs::symlink_metadata(&path).ok().as_ref());
            e.fda_may_help = fda;
        }
        out.push(e);
    }
    out.extend(system_data::unmeasurable());
    out.sort_by(|a, b| b.allocated_bytes.cmp(&a.allocated_bytes));
    out
}

// ─── Folder listing (drill-down) ──────────────────────────────────

pub const LIST_LIMIT: usize = 2000;

/// Stat-only listing of one folder. Folder sizes come from the last
/// storage scan when it measured them; files are measured exactly.
/// Content of private stores (mail, messages, keychains, chats) is not
/// listed at all.
pub fn list_folder(path: &Path, index: &DirIndex, home: &Path, apps: Option<Arc<AppIndex>>) -> Result<FolderListing, String> {
    let cls = Classifier::new(home.to_path_buf(), apps.clone());
    let class = cls.classify_dir(path, None);
    let disp = display_path(path);
    let mut listing = FolderListing {
        path: disp.to_string_lossy().into_owned(),
        parent: disp.parent().map(|p| p.to_string_lossy().into_owned()),
        entries: vec![],
        truncated: false,
        permission_denied: false,
        content_private: false,
        category: class.category,
        safety: class.safety,
        explanation: class.explanation.to_string(),
    };
    if crate::safety::protected_paths::ProtectedPaths::is_content_off_limits(path) {
        listing.content_private = true;
        return Ok(listing);
    }
    let rd = match std::fs::read_dir(path) {
        Ok(r) => r,
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
            listing.permission_denied = true;
            return Ok(listing);
        }
        Err(e) => return Err(format!("Couldn't open {}: {}", disp.display(), e)),
    };
    let idx = apps.unwrap_or_else(|| Arc::new(AppIndex::empty()));
    for entry in rd.flatten() {
        if listing.entries.len() >= LIST_LIMIT {
            listing.truncated = true;
            break;
        }
        let p = entry.path();
        let Ok(md) = std::fs::symlink_metadata(&p) else { continue };
        let st = walker::stat_of(&md);
        let name = entry.file_name().to_string_lossy().into_owned();
        let ft = md.file_type();
        let pd = display_path(&p);
        let key = pd.to_string_lossy().into_owned();
        let hidden = name.starts_with('.') || st.flag_hidden;
        let (logical, alloc, files, cat, safety, kind) = if ft.is_symlink() {
            (None, None, None, class.category, class.safety, "Link (not followed)".to_string())
        } else if ft.is_dir() {
            let c = cls.classify_dir(&p, Some(&class));
            let m = index.0.get(&key);
            (m.map(|d| d.logical_bytes), m.map(|d| d.allocated_bytes), m.map(|d| d.file_count), c.category, c.safety, "Folder".to_string())
        } else {
            let (c, s) = cls.classify_file(&name, &class);
            (Some(st.logical), Some(st.allocated), Some(1), c, s, if st.cloud_only { "Cloud-only file".into() } else { "File".into() })
        };
        listing.entries.push(FolderEntry {
            name,
            path: key,
            is_dir: ft.is_dir(),
            is_symlink: ft.is_symlink(),
            hidden,
            logical_bytes: logical,
            allocated_bytes: alloc,
            file_count: files,
            modified: st.mtime,
            category: cat,
            safety,
            owner_app: owner_for(&idx, home, &pd),
            kind,
        });
    }
    listing.entries.sort_by(|a, b| b.allocated_bytes.unwrap_or(0).cmp(&a.allocated_bytes.unwrap_or(0)).then(a.name.cmp(&b.name)));
    Ok(listing)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn home_fixture() -> PathBuf {
        let h = std::env::temp_dir().join(format!("mc-disc-{}", uuid::Uuid::new_v4()));
        let w = |p: &str, n: usize| {
            let f = h.join(p);
            fs::create_dir_all(f.parent().unwrap()).unwrap();
            fs::write(f, vec![1u8; n]).unwrap();
        };
        w("Documents/a.txt", 1000);
        w("Downloads/b.zip", 5000);
        w(".hidden/conf", 200);
        w("Library/Caches/com.gone.app/x", 3000);
        w("Library/Application Support/Some Folder/y", 700);
        h.canonicalize().unwrap()
    }

    #[test]
    fn custom_scope_end_to_end_report_is_honest() {
        let home = home_fixture();
        let ctl = Control::default();
        let live = Live::default();
        let req = DiscoveryRequest { scope: DiscoveryScope::Custom, performance: PerformanceMode::LowResource, ..Default::default() };
        let out = run(&req, Some(home.clone()), &ctl, &live, &home);
        let r = &out.report;
        assert!(!r.cancelled);
        assert_eq!(r.counters.files, 5);
        assert_eq!(r.counters.logical_bytes, 9900);
        assert_eq!(r.locations.len(), 1);
        assert_eq!(r.locations[0].status, InspectionStatus::FullyInspected);
        assert!(r.coverage_complete, "{:?}", r.locations);
        assert!(r.categories.iter().all(|c| c.file_count > 0), "no empty categories");
        let cat = |k| r.categories.iter().find(|c| c.category == k).map(|c| c.logical_bytes).unwrap_or(0);
        assert_eq!(cat(StorageCategory::Archives), 5000);
        assert_eq!(cat(StorageCategory::AppRemnants), 3000, "unattributed reverse-DNS cache = remnant");
        assert!(r.hidden.iter().any(|h| h.name == ".hidden"));
        assert!(r.unattributed.iter().any(|u| u.path.ends_with("com.gone.app")));
        assert!(r.unattributed.iter().any(|u| u.path.ends_with("Some Folder")));
        assert_eq!(r.overview.measured_bytes, r.counters.allocated_bytes);
        // Drill-down uses the measured folder sizes.
        let l = list_folder(&home, &out.index, &home, None).unwrap();
        let docs = l.entries.iter().find(|e| e.name == "Documents").unwrap();
        assert!(docs.allocated_bytes.is_some() && docs.is_dir);
        assert!(l.entries.iter().any(|e| e.name == ".hidden" && e.hidden));
        fs::remove_dir_all(home).ok();
    }

    #[test]
    fn listing_refuses_private_stores() {
        let home = crate::platform::home();
        let p = home.join(".ssh");
        if !p.is_dir() {
            return;
        }
        let l = list_folder(&p, &DirIndex::default(), &home, None).unwrap();
        assert!(l.content_private && l.entries.is_empty());
    }

    #[test]
    fn threads_are_bounded() {
        assert_eq!(threads_for(PerformanceMode::LowResource, None), 1);
        assert!(threads_for(PerformanceMode::Balanced, None) <= 4);
        assert!(threads_for(PerformanceMode::Balanced, Some(true)) <= 2);
        assert!(threads_for(PerformanceMode::Thorough, None) <= 16);
    }

    #[test]
    fn seeds_follow_scope() {
        let home = PathBuf::from("/Users/alex");
        assert_eq!(seeds(DiscoveryScope::Deep, &home, None, false, &[])[0].path, home);
        let c = seeds(DiscoveryScope::Custom, &home, Some(Path::new("/tmp/x")), false, &[]);
        assert_eq!(c.len(), 1);
        let full = seeds(DiscoveryScope::FullSystem, &home, None, false, &[]);
        assert_eq!(full.len(), 1);
        let ext = VolumeInfo {
            mount_point: "/Volumes/Backup".into(), name: "Backup".into(), filesystem: "apfs".into(), device: "".into(),
            total_bytes: 1, available_bytes: 1, used_bytes: 0, is_root: false, is_data_volume: false, is_read_only: false,
            is_local: true, is_network: false, is_external: true, walked: false,
        };
        assert_eq!(seeds(DiscoveryScope::FullSystem, &home, None, true, &[ext]).len(), 2);
    }

    #[test]
    fn eta_only_when_meaningful() {
        let live = Live::default();
        let p = progress_snapshot("x", &live, Instant::now(), Some(1000), false, 2, None, false);
        assert!(p.eta_ms.is_none(), "no ETA in the first seconds or without progress");
        let p = progress_snapshot("x", &live, Instant::now(), None, false, 2, None, false);
        assert!(p.eta_ms.is_none());
    }
}

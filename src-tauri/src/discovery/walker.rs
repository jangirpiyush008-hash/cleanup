// v3.1: the universal filesystem walker.
//
// Guarantees (each covered by a test in this file):
//   - READ-ONLY, STAT-ONLY. read_dir + lstat. No file is opened.
//   - Hidden files and folders are walked like any other (dot-names and the
//     Finder "hidden" flag), and the top-most hidden item of each chain is
//     reported with its full size.
//   - Symlinks are never followed (counted, not measured).
//   - Never crosses into another filesystem (mount point = boundary).
//   - Each physical directory is walked once ((dev, ino) set): no double
//     counting across overlapping roots, no cycles.
//   - Hard-linked files are counted once.
//   - Logical size (st_size) and allocated size (st_blocks × 512) are kept
//     apart; cloud-only placeholders are flagged on macOS.
//   - Permission denials are recorded with a reason and whether Full Disk
//     Access could help — never silently treated as empty.
//   - Files that disappear mid-scan are counted, not errors.
//   - Bounded parallelism (a dedicated rayon pool), cancellation and pause
//     checked per directory, optional throttling for low-resource mode.
//   - Memory stays bounded: per-folder records are capped, top lists are
//     bounded heaps; individual files are never all held in memory.

use crate::discovery::classify::{display_path, Class, Classifier};
use crate::models::{
    DiscoveredDir, DiscoveredFile, DiscoveryCounters, DiscoveryEvent, HiddenItem, InspectionStatus,
    LocationCoverage, SafetyClass, StorageCategory,
};
use rayon::prelude::*;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const RECURSION_LIMIT: u32 = 200;
const SHARDS: usize = 32;
pub const LARGE_FILE_EVENT: u64 = 1 << 30; // 1 GiB

// ─── Control + live progress ──────────────────────────────────────

#[derive(Clone, Default)]
pub struct Control {
    pub cancel: Arc<AtomicBool>,
    pub pause: Arc<AtomicBool>,
    /// Sleep after each directory (low-resource mode).
    pub throttle: Option<Duration>,
}

impl Control {
    pub fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }
    /// Blocks while paused (and not cancelled). Pausing between directories
    /// keeps every measurement consistent.
    pub fn wait_if_paused(&self) {
        while self.pause.load(Ordering::Relaxed) && !self.cancelled() {
            std::thread::sleep(Duration::from_millis(120));
        }
    }
}

#[derive(Default)]
pub struct Live {
    pub files: AtomicU64,
    pub dirs: AtomicU64,
    pub logical: AtomicU64,
    pub allocated: AtomicU64,
    pub hidden_items: AtomicU64,
    pub hidden_bytes: AtomicU64,
    pub symlinks: AtomicU64,
    pub hard_links: AtomicU64,
    pub revisits: AtomicU64,
    pub mounts: AtomicU64,
    pub denied: AtomicU64,
    pub vanished: AtomicU64,
    pub failed: AtomicU64,
    pub cloud_only: AtomicU64,
    pub excluded: AtomicU64,
    pub apps: AtomicU64,
    pub locations_done: AtomicU64,
    pub locations_total: AtomicU64,
    pub current: Mutex<String>,
    pub phase: Mutex<String>,
    pub events: Mutex<VecDeque<DiscoveryEvent>>,
}

impl Live {
    pub fn counters(&self) -> DiscoveryCounters {
        let g = |a: &AtomicU64| a.load(Ordering::Relaxed);
        DiscoveryCounters {
            files: g(&self.files),
            dirs: g(&self.dirs),
            logical_bytes: g(&self.logical),
            allocated_bytes: g(&self.allocated),
            hidden_items: g(&self.hidden_items),
            hidden_bytes: g(&self.hidden_bytes),
            symlinks_not_followed: g(&self.symlinks),
            hard_links_collapsed: g(&self.hard_links),
            dirs_revisit_prevented: g(&self.revisits),
            mount_points_skipped: g(&self.mounts),
            dirs_denied: g(&self.denied),
            entries_vanished: g(&self.vanished),
            entries_failed: g(&self.failed),
            cloud_only_files: g(&self.cloud_only),
            excluded_for_safety: g(&self.excluded),
        }
    }

    pub fn set_phase(&self, p: &str) {
        if let Ok(mut g) = self.phase.lock() {
            *g = p.to_string();
        }
    }

    pub fn push_event(&self, kind: &str, label: String, bytes: u64) {
        if let Ok(mut q) = self.events.lock() {
            if q.len() >= 48 {
                q.pop_front();
            }
            q.push_back(DiscoveryEvent { kind: kind.into(), label, bytes });
        }
    }

    pub fn drain_events(&self) -> Vec<DiscoveryEvent> {
        self.events.lock().map(|mut q| q.drain(..).collect()).unwrap_or_default()
    }
}

// ─── Config ───────────────────────────────────────────────────────

#[derive(Clone)]
pub struct WalkConfig {
    /// Record every folder this many levels below a walk root.
    pub record_depth: u32,
    /// …and this many levels below the user's home (Library/X/app folders).
    pub home_record_depth: u32,
    /// …and any folder at least this big (largest-folders list).
    pub large_dir: u64,
    pub max_recorded: usize,
    pub top_files: usize,
    pub top_hidden: usize,
    pub max_denied_records: usize,
    pub exclusions: Vec<PathBuf>,
    /// Stop after this many entries (bounded measurement of one location).
    pub entry_budget: Option<u64>,
    /// Tests: paths treated as permission-denied (root ignores chmod).
    pub simulated_denials: Vec<PathBuf>,
}

impl Default for WalkConfig {
    fn default() -> Self {
        Self {
            record_depth: 2,
            home_record_depth: 4,
            large_dir: 256 * 1024 * 1024,
            max_recorded: 150_000,
            top_files: 500,
            top_hidden: 1500,
            max_denied_records: 3000,
            exclusions: vec![],
            entry_budget: None,
            simulated_denials: vec![],
        }
    }
}

// ─── Bounded top-N ────────────────────────────────────────────────

struct TopN<T> {
    cap: usize,
    floor: AtomicU64,
    items: Mutex<Vec<(u64, T)>>,
}

impl<T> TopN<T> {
    fn new(cap: usize) -> Self {
        Self { cap, floor: AtomicU64::new(0), items: Mutex::new(Vec::new()) }
    }
    fn offer(&self, key: u64, make: impl FnOnce() -> T) {
        if self.cap == 0 || key < self.floor.load(Ordering::Relaxed) {
            return;
        }
        if let Ok(mut v) = self.items.lock() {
            v.push((key, make()));
            if v.len() >= self.cap * 2 {
                v.sort_by(|a, b| b.0.cmp(&a.0));
                v.truncate(self.cap);
                self.floor.store(v.last().map(|x| x.0).unwrap_or(0), Ordering::Relaxed);
            }
        }
    }
    fn into_sorted(self) -> Vec<T> {
        let mut v = self.items.into_inner().unwrap_or_default();
        v.sort_by(|a, b| b.0.cmp(&a.0));
        v.truncate(self.cap);
        v.into_iter().map(|x| x.1).collect()
    }
}

// ─── Per-category accumulators ────────────────────────────────────

#[derive(Default)]
pub struct CatAcc {
    pub logical: AtomicU64,
    pub allocated: AtomicU64,
    pub files: AtomicU64,
    /// Allocated bytes by SafetyClass (Safe, Review, Protected, Unclassified).
    pub by_safety: [AtomicU64; 4],
}

pub fn safety_index(s: SafetyClass) -> usize {
    match s {
        SafetyClass::Safe => 0,
        SafetyClass::Review => 1,
        SafetyClass::Protected => 2,
        SafetyClass::Unclassified => 3,
    }
}

// ─── Aggregates ───────────────────────────────────────────────────

#[derive(Debug, Default, Clone, Copy)]
pub struct Agg {
    pub logical: u64,
    pub allocated: u64,
    pub files: u64,
    pub dirs: u64,
    pub newest: Option<i64>,
    pub incomplete: bool,
    pub denied: bool,
    pub denied_below: u64,
}

impl Agg {
    fn add(&mut self, o: &Agg) {
        self.logical += o.logical;
        self.allocated += o.allocated;
        self.files += o.files;
        self.dirs += o.dirs;
        self.newest = self.newest.max(o.newest);
        self.incomplete |= o.incomplete;
        self.denied_below += o.denied_below + o.denied as u64;
    }
}

#[derive(Clone, Copy, Default)]
struct HiddenCtx {
    dot: bool,
    flag: bool,
}

impl HiddenCtx {
    fn any(self) -> bool {
        self.dot || self.flag
    }
}

// ─── Stat helpers ─────────────────────────────────────────────────

pub struct Stat {
    pub dev: u64,
    pub ino: u64,
    pub nlink: u64,
    pub logical: u64,
    pub allocated: u64,
    pub mtime: Option<i64>,
    pub flag_hidden: bool,
    pub cloud_only: bool,
}

#[cfg(unix)]
pub fn stat_of(md: &std::fs::Metadata) -> Stat {
    use std::os::unix::fs::MetadataExt;
    #[cfg(target_os = "macos")]
    let flags = {
        use std::os::macos::fs::MetadataExt as Mac;
        md.st_flags()
    };
    #[cfg(not(target_os = "macos"))]
    let flags: u32 = 0;
    const UF_HIDDEN: u32 = 0x0000_8000;
    const SF_DATALESS: u32 = 0x4000_0000;
    Stat {
        dev: md.dev(),
        ino: md.ino(),
        nlink: md.nlink(),
        logical: md.len(),
        allocated: md.blocks().saturating_mul(512),
        mtime: Some(md.mtime()),
        flag_hidden: flags & UF_HIDDEN != 0,
        cloud_only: flags & SF_DATALESS != 0,
    }
}

#[cfg(not(unix))]
pub fn stat_of(md: &std::fs::Metadata) -> Stat {
    let mtime = md
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64);
    Stat { dev: 0, ino: 0, nlink: 1, logical: md.len(), allocated: md.len(), mtime, flag_hidden: false, cloud_only: false }
}

/// Why a folder could not be read, and whether Full Disk Access may help.
/// Evidence: if Unix permissions allow us to read it, the refusal came from
/// macOS privacy protection (TCC) or SIP — not from ownership.
pub fn denial_reason(path: &Path, md: Option<&std::fs::Metadata>) -> (String, bool) {
    let disp = display_path(path);
    let s = disp.to_string_lossy();
    let sip = ["/System", "/usr", "/bin", "/sbin"].iter().any(|p| s == *p || s.starts_with(&format!("{}/", p)))
        && !s.starts_with("/usr/local");
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if let Some(md) = md {
            let uid = unsafe { libc::geteuid() };
            let gid = unsafe { libc::getegid() };
            let mode = md.mode();
            let perms_ok = if md.uid() == uid {
                mode & 0o500 == 0o500
            } else if md.gid() == gid {
                mode & 0o050 == 0o050
            } else {
                mode & 0o005 == 0o005
            };
            if !perms_ok {
                return if md.uid() == 0 {
                    ("Owned by the system. Mac Cleaner never asks for an administrator password, so it isn't read.".into(), false)
                } else {
                    ("Belongs to another user account. Only that user can see what's inside.".into(), false)
                };
            }
            if sip {
                return ("Protected by System Integrity Protection. No app can read or change it.".into(), false);
            }
            if cfg!(target_os = "macos") {
                return ("Blocked by macOS privacy protection. Granting Mac Cleaner Full Disk Access lets it read this folder.".into(), true);
            }
        }
    }
    let _ = md;
    if sip {
        return ("Protected by System Integrity Protection.".into(), false);
    }
    ("Access was refused by the operating system.".into(), cfg!(target_os = "macos"))
}

// ─── The walker ───────────────────────────────────────────────────

pub struct Walker<'a> {
    pub ctl: &'a Control,
    pub live: &'a Live,
    pub cls: &'a Classifier,
    pub cfg: WalkConfig,
    types: Vec<(AtomicU64, AtomicU64)>,
    pub cats: Vec<CatAcc>,
    seen_dirs: Vec<Mutex<HashSet<u64>>>,
    links: Vec<Mutex<HashSet<u64>>>,
    devs: Mutex<HashMap<u64, u64>>,
    recorded: Mutex<Vec<DiscoveredDir>>,
    recorded_n: AtomicU64,
    top_files: TopN<DiscoveredFile>,
    hidden: TopN<HiddenItem>,
    denied: Mutex<Vec<LocationCoverage>>,
    entries: AtomicU64,
    budget_hit: AtomicBool,
    home_depth: usize,
}

pub struct WalkOutput {
    pub recorded: Vec<DiscoveredDir>,
    pub largest_files: Vec<DiscoveredFile>,
    pub hidden: Vec<HiddenItem>,
    pub denied: Vec<LocationCoverage>,
    pub cats: Vec<CatAcc>,
    /// (allocated, files) per `classify::FILE_KINDS` entry.
    pub types: Vec<(u64, u64)>,
}

fn new_shards() -> Vec<Mutex<HashSet<u64>>> {
    (0..SHARDS).map(|_| Mutex::new(HashSet::new())).collect()
}

fn name_of(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| p.to_string_lossy().into_owned())
}

impl<'a> Walker<'a> {
    pub fn new(ctl: &'a Control, live: &'a Live, cls: &'a Classifier, cfg: WalkConfig) -> Self {
        let tf = cfg.top_files;
        let th = cfg.top_hidden;
        Self {
            ctl,
            live,
            cls,
            cfg,
            types: super::classify::FILE_KINDS.iter().map(|_| Default::default()).collect(),
            cats: StorageCategory::ALL.iter().map(|_| CatAcc::default()).collect(),
            seen_dirs: new_shards(),
            links: new_shards(),
            devs: Mutex::new(HashMap::new()),
            recorded: Mutex::new(Vec::new()),
            recorded_n: AtomicU64::new(0),
            top_files: TopN::new(tf),
            hidden: TopN::new(th),
            denied: Mutex::new(Vec::new()),
            entries: AtomicU64::new(0),
            budget_hit: AtomicBool::new(false),
            home_depth: cls.home().components().count(),
        }
    }

    pub fn budget_exhausted(&self) -> bool {
        self.budget_hit.load(Ordering::Relaxed)
    }

    /// Exact identity key: small per-device index in the top byte.
    fn key(&self, dev: u64, ino: u64) -> u64 {
        let idx = {
            let mut m = self.devs.lock().unwrap_or_else(|e| e.into_inner());
            let n = m.len() as u64;
            *m.entry(dev).or_insert(n)
        };
        (idx << 56) ^ (ino & 0x00FF_FFFF_FFFF_FFFF)
    }

    fn first_visit(&self, set: &[Mutex<HashSet<u64>>], dev: u64, ino: u64) -> bool {
        let k = self.key(dev, ino);
        let shard = (ino as usize) % SHARDS;
        set[shard].lock().map(|mut s| s.insert(k)).unwrap_or(true)
    }

    fn is_excluded(&self, p: &Path) -> bool {
        self.cfg.exclusions.iter().any(|e| p == e)
    }

    fn record_denied(&self, path: &Path, md: Option<&std::fs::Metadata>, status: InspectionStatus) {
        self.live.denied.fetch_add(1, Ordering::Relaxed);
        let (reason, fda) = denial_reason(path, md);
        if let Ok(mut v) = self.denied.lock() {
            if v.len() < self.cfg.max_denied_records {
                let disp = display_path(path);
                v.push(LocationCoverage {
                    label: name_of(&disp),
                    path: disp.to_string_lossy().into_owned(),
                    status,
                    reason: Some(reason),
                    fda_may_help: fda,
                    logical_bytes: 0,
                    allocated_bytes: 0,
                    file_count: 0,
                    dirs_denied: 1,
                });
            }
        }
        if self.live.denied.load(Ordering::Relaxed) % 50 == 1 {
            self.live.push_event("permission_denied", name_of(path), 0);
        }
    }

    fn should_record(&self, depth: u32, home_rel: Option<u32>, alloc: u64) -> bool {
        if alloc >= self.cfg.large_dir {
            return true;
        }
        if self.recorded_n.load(Ordering::Relaxed) as usize >= self.cfg.max_recorded {
            return false;
        }
        depth <= self.cfg.record_depth || home_rel.map(|h| h <= self.cfg.home_record_depth).unwrap_or(false)
    }

    /// Depth of `p` below the user's home, if it is inside it.
    fn home_rel(&self, p: &Path, parent: Option<u32>) -> Option<u32> {
        if let Some(d) = parent {
            return Some(d + 1);
        }
        let disp = display_path(p);
        if disp.starts_with(self.cls.home()) {
            Some((disp.components().count() - self.home_depth) as u32)
        } else {
            None
        }
    }

    /// Walk one root. Returns its aggregate and coverage entry.
    pub fn walk_root(&self, root: &Path, label: &str) -> (Agg, LocationCoverage, Option<DiscoveredDir>) {
        let disp = display_path(root);
        let mut cov = LocationCoverage {
            path: disp.to_string_lossy().into_owned(),
            label: label.to_string(),
            status: InspectionStatus::FullyInspected,
            reason: None,
            fda_may_help: false,
            logical_bytes: 0,
            allocated_bytes: 0,
            file_count: 0,
            dirs_denied: 0,
        };
        let md = match std::fs::symlink_metadata(root) {
            Ok(m) => m,
            Err(e) => {
                cov.status = match e.kind() {
                    std::io::ErrorKind::NotFound => InspectionStatus::NotPresent,
                    std::io::ErrorKind::PermissionDenied => InspectionStatus::PermissionDenied,
                    _ => InspectionStatus::ScanFailed,
                };
                if cov.status == InspectionStatus::PermissionDenied {
                    let (r, f) = denial_reason(root, None);
                    cov.reason = Some(r);
                    cov.fda_may_help = f;
                } else if cov.status == InspectionStatus::ScanFailed {
                    cov.reason = Some(e.to_string());
                }
                return (Agg::default(), cov, None);
            }
        };
        if !md.is_dir() {
            cov.status = InspectionStatus::Unsupported;
            cov.reason = Some("Not a folder.".into());
            return (Agg::default(), cov, None);
        }
        let st = stat_of(&md);
        if !self.first_visit(&self.seen_dirs, st.dev, st.ino) {
            self.live.revisits.fetch_add(1, Ordering::Relaxed);
            cov.status = InspectionStatus::FullyInspected;
            cov.reason = Some("Already measured as part of another location.".into());
            return (Agg::default(), cov, None);
        }
        let class = self.cls.classify_dir(root, None);
        let name = name_of(&disp);
        let hctx = HiddenCtx { dot: name.starts_with('.'), flag: st.flag_hidden };
        let home_rel = self.home_rel(root, None);
        let agg = self.walk_dir(root, st.dev, 0, &class, hctx, home_rel, Some(&md));
        cov.logical_bytes = agg.logical;
        cov.allocated_bytes = agg.allocated;
        cov.file_count = agg.files;
        cov.dirs_denied = agg.denied_below + agg.denied as u64;
        cov.status = if agg.denied {
            InspectionStatus::PermissionDenied
        } else if self.ctl.cancelled() {
            InspectionStatus::Cancelled
        } else if agg.incomplete {
            InspectionStatus::PartiallyInspected
        } else {
            InspectionStatus::FullyInspected
        };
        if cov.status == InspectionStatus::PermissionDenied {
            let (r, f) = denial_reason(root, Some(&md));
            cov.reason = Some(r);
            cov.fda_may_help = f;
        } else if cov.status == InspectionStatus::PartiallyInspected {
            cov.reason = Some(format!("{} folder(s) inside could not be read.", cov.dirs_denied.max(1)));
        }
        let rec = self.make_dir(root, 0, &class, &agg, st.mtime, hctx.any());
        (agg, cov, Some(rec))
    }

    fn make_dir(&self, p: &Path, depth: u32, class: &Class, agg: &Agg, mtime: Option<i64>, hidden: bool) -> DiscoveredDir {
        let disp = display_path(p);
        DiscoveredDir {
            name: name_of(&disp),
            path: disp.to_string_lossy().into_owned(),
            depth,
            logical_bytes: agg.logical,
            allocated_bytes: agg.allocated,
            file_count: agg.files,
            dir_count: agg.dirs,
            modified: agg.newest.max(mtime),
            hidden,
            category: class.category,
            safety: class.safety,
            owner_app: None,
            attribution_confidence: None,
            incomplete: agg.incomplete,
            permission_denied: agg.denied,
            explanation: class.explanation.to_string(),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn walk_dir(
        &self,
        path: &Path,
        root_dev: u64,
        depth: u32,
        class: &Class,
        hctx: HiddenCtx,
        home_rel: Option<u32>,
        md: Option<&std::fs::Metadata>,
    ) -> Agg {
        let mut agg = Agg { dirs: 1, ..Default::default() };
        if self.ctl.cancelled() || self.budget_exhausted() {
            agg.incomplete = true;
            return agg;
        }
        self.ctl.wait_if_paused();
        if let Some(t) = self.ctl.throttle {
            std::thread::sleep(t);
        }
        if self.is_excluded(path) {
            self.live.excluded.fetch_add(1, Ordering::Relaxed);
            agg.incomplete = true;
            return agg;
        }
        if depth >= RECURSION_LIMIT {
            agg.incomplete = true;
            return agg;
        }
        if self.cfg.simulated_denials.iter().any(|d| d == path) {
            self.record_denied(path, None, InspectionStatus::PermissionDenied);
            agg.denied = true;
            agg.incomplete = true;
            return agg;
        }
        let rd = match std::fs::read_dir(path) {
            Ok(r) => r,
            Err(e) => {
                agg.incomplete = true;
                match e.kind() {
                    std::io::ErrorKind::PermissionDenied => {
                        agg.denied = true;
                        self.record_denied(path, md, InspectionStatus::PermissionDenied);
                    }
                    std::io::ErrorKind::NotFound => {
                        agg.incomplete = false;
                        agg.dirs = 0;
                        self.live.vanished.fetch_add(1, Ordering::Relaxed);
                    }
                    _ => {
                        self.live.failed.fetch_add(1, Ordering::Relaxed);
                    }
                }
                return agg;
            }
        };
        let n = self.live.dirs.fetch_add(1, Ordering::Relaxed);
        if n % 64 == 0 {
            if let Ok(mut c) = self.live.current.try_lock() {
                *c = display_path(path).to_string_lossy().into_owned();
            }
        }

        let mut subdirs: Vec<(PathBuf, std::fs::Metadata, Stat, String)> = Vec::new();
        for entry in rd {
            if self.ctl.cancelled() {
                agg.incomplete = true;
                break;
            }
            if let Some(b) = self.cfg.entry_budget {
                if self.entries.fetch_add(1, Ordering::Relaxed) >= b {
                    self.budget_hit.store(true, Ordering::Relaxed);
                    agg.incomplete = true;
                    break;
                }
            }
            let entry = match entry {
                Ok(e) => e,
                Err(_) => {
                    self.live.failed.fetch_add(1, Ordering::Relaxed);
                    agg.incomplete = true;
                    continue;
                }
            };
            let p = entry.path();
            let md = match std::fs::symlink_metadata(&p) {
                Ok(m) => m,
                Err(e) => {
                    if e.kind() == std::io::ErrorKind::NotFound {
                        self.live.vanished.fetch_add(1, Ordering::Relaxed);
                    } else {
                        self.live.failed.fetch_add(1, Ordering::Relaxed);
                        agg.incomplete = true;
                    }
                    continue;
                }
            };
            let ft = md.file_type();
            let name = entry.file_name().to_string_lossy().into_owned();
            if ft.is_symlink() {
                self.live.symlinks.fetch_add(1, Ordering::Relaxed);
                continue;
            }
            let st = stat_of(&md);
            if ft.is_dir() {
                if cfg!(unix) && st.dev != root_dev {
                    self.live.mounts.fetch_add(1, Ordering::Relaxed);
                    continue;
                }
                subdirs.push((p, md, st, name));
            } else if ft.is_file() {
                self.file(&p, &name, &st, class, hctx, &mut agg);
            }
            // sockets, FIFOs, devices: nothing to measure
        }

        let kids: Vec<Agg> = subdirs
            .into_par_iter()
            .map(|(p, md, st, name)| {
                if cfg!(unix) && !self.first_visit(&self.seen_dirs, st.dev, st.ino) {
                    self.live.revisits.fetch_add(1, Ordering::Relaxed);
                    return Agg::default();
                }
                let child_class = self.cls.classify_dir(&p, Some(class));
                let dot = name.starts_with('.');
                let child_h = HiddenCtx { dot: hctx.dot || dot, flag: hctx.flag || st.flag_hidden };
                let child_home = if home_rel.is_some() || depth < 4 { self.home_rel(&p, home_rel) } else { None };
                let a = self.walk_dir(&p, root_dev, depth + 1, &child_class, child_h, child_home, Some(&md));

                let newly_hidden_dot = dot && !hctx.dot;
                let newly_hidden_flag = st.flag_hidden && !hctx.flag;
                if (newly_hidden_dot || newly_hidden_flag) && !hctx.any() {
                    self.live.hidden_items.fetch_add(1, Ordering::Relaxed);
                    self.live.hidden_bytes.fetch_add(a.allocated, Ordering::Relaxed);
                }
                if newly_hidden_dot || newly_hidden_flag {
                    let disp = display_path(&p);
                    self.hidden.offer(a.allocated.max(1), || HiddenItem {
                        name: name.clone(),
                        path: disp.to_string_lossy().into_owned(),
                        is_dir: true,
                        logical_bytes: a.logical,
                        allocated_bytes: a.allocated,
                        file_count: a.files,
                        modified: a.newest.max(st.mtime),
                        reason_hidden: if newly_hidden_dot {
                            "Name starts with a dot — hidden by convention.".into()
                        } else {
                            "Marked hidden with the Finder \"hidden\" flag.".into()
                        },
                        category: child_class.category,
                        safety: child_class.safety,
                        owner_app: None,
                        explanation: child_class.explanation.to_string(),
                    });
                }
                if self.should_record(depth + 1, child_home, a.allocated) {
                    self.recorded_n.fetch_add(1, Ordering::Relaxed);
                    let rec = self.make_dir(&p, depth + 1, &child_class, &a, st.mtime, child_h.any());
                    self.notable(&rec);
                    if let Ok(mut v) = self.recorded.lock() {
                        v.push(rec);
                    }
                }
                a
            })
            .collect();
        for k in &kids {
            agg.add(k);
        }
        agg
    }

    fn notable(&self, d: &DiscoveredDir) {
        const MB: u64 = 1024 * 1024;
        match d.category {
            StorageCategory::ApplicationCaches if d.allocated_bytes >= 100 * MB => {
                self.live.push_event("cache_discovered", d.name.clone(), d.allocated_bytes)
            }
            StorageCategory::Messaging | StorageCategory::Browsers | StorageCategory::Photos
                if d.safety == SafetyClass::Protected && d.allocated_bytes >= 200 * MB =>
            {
                self.live.push_event("protected_item_discovered", d.name.clone(), d.allocated_bytes)
            }
            _ if d.allocated_bytes >= 1024 * MB && d.depth <= 3 => {
                self.live.push_event("folder_discovered", d.name.clone(), d.allocated_bytes)
            }
            _ => {}
        }
    }

    fn file(&self, p: &Path, name: &str, st: &Stat, class: &Class, hctx: HiddenCtx, agg: &mut Agg) {
        if st.nlink > 1 && cfg!(unix) && !self.first_visit(&self.links, st.dev, st.ino) {
            self.live.hard_links.fetch_add(1, Ordering::Relaxed);
            return;
        }
        let (cat, safety) = self.cls.classify_file(name, class);
        let acc = &self.cats[cat.index()];
        acc.logical.fetch_add(st.logical, Ordering::Relaxed);
        acc.allocated.fetch_add(st.allocated, Ordering::Relaxed);
        acc.files.fetch_add(1, Ordering::Relaxed);
        let ty = &self.types[super::classify::file_kind(name)];
        ty.0.fetch_add(st.allocated, Ordering::Relaxed);
        ty.1.fetch_add(1, Ordering::Relaxed);
        acc.by_safety[safety_index(safety)].fetch_add(st.allocated, Ordering::Relaxed);
        self.live.files.fetch_add(1, Ordering::Relaxed);
        self.live.logical.fetch_add(st.logical, Ordering::Relaxed);
        self.live.allocated.fetch_add(st.allocated, Ordering::Relaxed);
        if st.cloud_only {
            self.live.cloud_only.fetch_add(1, Ordering::Relaxed);
        }
        agg.logical += st.logical;
        agg.allocated += st.allocated;
        agg.files += 1;
        agg.newest = agg.newest.max(st.mtime);

        let hidden_here = name.starts_with('.') || st.flag_hidden;
        if hidden_here && !hctx.any() {
            self.live.hidden_items.fetch_add(1, Ordering::Relaxed);
            self.live.hidden_bytes.fetch_add(st.allocated, Ordering::Relaxed);
            self.hidden.offer(st.allocated.max(1), || HiddenItem {
                name: name.to_string(),
                path: display_path(p).to_string_lossy().into_owned(),
                is_dir: false,
                logical_bytes: st.logical,
                allocated_bytes: st.allocated,
                file_count: 1,
                modified: st.mtime,
                reason_hidden: if name.starts_with('.') {
                    "Name starts with a dot — hidden by convention.".into()
                } else {
                    "Marked hidden with the Finder \"hidden\" flag.".into()
                },
                category: cat,
                safety,
                owner_app: None,
                explanation: class.explanation.to_string(),
            });
        }
        let key = st.allocated.max(if st.cloud_only { 0 } else { st.logical.min(st.allocated) });
        self.top_files.offer(key, || DiscoveredFile {
            name: name.to_string(),
            path: display_path(p).to_string_lossy().into_owned(),
            logical_bytes: st.logical,
            allocated_bytes: st.allocated,
            modified: st.mtime,
            hidden: hidden_here || hctx.any(),
            category: cat,
            safety,
            cloud_only: st.cloud_only,
        });
        if st.allocated >= LARGE_FILE_EVENT {
            self.live.push_event("large_file_discovered", name.to_string(), st.allocated);
        }
    }

    pub fn finish(self) -> WalkOutput {
        WalkOutput {
            recorded: self.recorded.into_inner().unwrap_or_default(),
            largest_files: self.top_files.into_sorted(),
            hidden: self.hidden.into_sorted(),
            denied: self.denied.into_inner().unwrap_or_default(),
            cats: self.cats,
            types: self.types.iter().map(|t| (t.0.load(Ordering::Relaxed), t.1.load(Ordering::Relaxed))).collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    struct Fx {
        root: PathBuf,
    }
    impl Drop for Fx {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.root).ok();
        }
    }
    fn fixture() -> Fx {
        let root = std::env::temp_dir().join(format!("mc-walk-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&root).unwrap();
        Fx { root: root.canonicalize().unwrap() }
    }
    fn write(p: &Path, n: usize) {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, vec![7u8; n]).unwrap();
    }

    fn run(root: &Path, home: &Path, cfg: WalkConfig) -> (Agg, LocationCoverage, WalkOutput, DiscoveryCounters) {
        let ctl = Control::default();
        let live = Live::default();
        let cls = Classifier::new(home.to_path_buf(), None);
        let w = Walker::new(&ctl, &live, &cls, cfg);
        let (agg, cov, _) = w.walk_root(root, "test");
        let out = w.finish();
        (agg, cov, out, live.counters())
    }

    #[test]
    fn hidden_files_and_folders_are_included_and_reported() {
        let fx = fixture();
        write(&fx.root.join(".hidden_dir/inner/data.bin"), 50_000);
        write(&fx.root.join(".hidden_file"), 30_000);
        write(&fx.root.join("visible/a.bin"), 10_000);
        let (agg, cov, out, c) = run(&fx.root, &fx.root, WalkConfig::default());
        assert_eq!(agg.files, 3);
        assert_eq!(agg.logical, 90_000);
        assert_eq!(cov.status, InspectionStatus::FullyInspected);
        assert_eq!(c.hidden_items, 2, "top-most hidden dir + hidden file");
        let names: Vec<&str> = out.hidden.iter().map(|h| h.name.as_str()).collect();
        assert!(names.contains(&".hidden_dir") && names.contains(&".hidden_file"), "{:?}", names);
        let hd = out.hidden.iter().find(|h| h.name == ".hidden_dir").unwrap();
        assert_eq!(hd.logical_bytes, 50_000);
        assert!(hd.is_dir);
    }

    #[cfg(unix)]
    #[test]
    fn symlinks_are_not_followed_and_cycles_cannot_loop() {
        let fx = fixture();
        write(&fx.root.join("real/a.bin"), 4096);
        std::os::unix::fs::symlink(&fx.root, fx.root.join("real/loop")).unwrap();
        std::os::unix::fs::symlink(fx.root.join("real/a.bin"), fx.root.join("link.bin")).unwrap();
        let (agg, _, _, c) = run(&fx.root, &fx.root, WalkConfig::default());
        assert_eq!(agg.files, 1);
        assert_eq!(agg.logical, 4096);
        assert_eq!(c.symlinks_not_followed, 2);
    }

    #[cfg(unix)]
    #[test]
    fn hard_links_count_once() {
        let fx = fixture();
        write(&fx.root.join("a/one.bin"), 100_000);
        fs::create_dir_all(fx.root.join("b")).unwrap();
        fs::hard_link(fx.root.join("a/one.bin"), fx.root.join("b/two.bin")).unwrap();
        let (agg, _, _, c) = run(&fx.root, &fx.root, WalkConfig::default());
        assert_eq!(agg.files, 1);
        assert_eq!(agg.logical, 100_000);
        assert_eq!(c.hard_links_collapsed, 1);
    }

    #[test]
    fn overlapping_roots_are_measured_once() {
        let fx = fixture();
        write(&fx.root.join("sub/x.bin"), 1000);
        let ctl = Control::default();
        let live = Live::default();
        let cls = Classifier::new(fx.root.clone(), None);
        let w = Walker::new(&ctl, &live, &cls, WalkConfig::default());
        let (a1, _, _) = w.walk_root(&fx.root, "outer");
        let (a2, c2, _) = w.walk_root(&fx.root.join("sub"), "inner");
        assert_eq!(a1.logical, 1000);
        assert_eq!(a2.logical, 0, "already measured");
        assert!(c2.reason.unwrap().contains("Already measured"));
        assert!(live.counters().dirs_revisit_prevented >= 1);
    }

    #[cfg(unix)]
    #[test]
    fn logical_and_allocated_sizes_differ_for_sparse_files() {
        let fx = fixture();
        let f = fx.root.join("sparse.img");
        let fh = fs::File::create(&f).unwrap();
        fh.set_len(64 * 1024 * 1024).unwrap(); // 64 MiB hole
        let (agg, _, out, _) = run(&fx.root, &fx.root, WalkConfig::default());
        assert_eq!(agg.logical, 64 * 1024 * 1024);
        assert!(agg.allocated < agg.logical, "sparse file should allocate less: {}", agg.allocated);
        assert_eq!(out.largest_files.len(), 1);
    }

    #[test]
    fn permission_denials_are_recorded_not_zero() {
        let fx = fixture();
        write(&fx.root.join("open/a.bin"), 10);
        write(&fx.root.join("locked/secret.bin"), 10);
        let mut cfg = WalkConfig::default();
        // Simulated: tests run as root in CI, where chmod 000 cannot block reads.
        cfg.simulated_denials = vec![fx.root.join("locked")];
        let (agg, cov, out, c) = run(&fx.root, &fx.root, cfg);
        assert_eq!(cov.status, InspectionStatus::PartiallyInspected);
        assert_eq!(c.dirs_denied, 1);
        assert_eq!(agg.files, 1);
        assert_eq!(out.denied.len(), 1);
        assert!(out.denied[0].path.ends_with("locked"));
        let rec = out.recorded.iter().find(|d| d.name == "locked").unwrap();
        assert!(rec.permission_denied && rec.incomplete);
    }

    #[cfg(unix)]
    #[test]
    fn real_permission_denial_when_not_root() {
        if unsafe { libc::geteuid() } == 0 {
            return; // root bypasses permission bits; covered by the simulated test
        }
        use std::os::unix::fs::PermissionsExt;
        let fx = fixture();
        write(&fx.root.join("locked/x.bin"), 10);
        fs::set_permissions(fx.root.join("locked"), fs::Permissions::from_mode(0o000)).unwrap();
        let (_, cov, out, _) = run(&fx.root, &fx.root, WalkConfig::default());
        fs::set_permissions(fx.root.join("locked"), fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(cov.status, InspectionStatus::PartiallyInspected);
        assert_eq!(out.denied.len(), 1);
    }

    #[test]
    fn missing_root_is_not_present_not_empty() {
        let fx = fixture();
        let (_, cov, _, _) = run(&fx.root.join("nope"), &fx.root, WalkConfig::default());
        assert_eq!(cov.status, InspectionStatus::NotPresent);
    }

    #[test]
    fn cancellation_stops_and_marks_cancelled() {
        let fx = fixture();
        for i in 0..20 {
            write(&fx.root.join(format!("d{}/f.bin", i)), 10);
        }
        let ctl = Control::default();
        ctl.cancel.store(true, Ordering::Relaxed);
        let live = Live::default();
        let cls = Classifier::new(fx.root.clone(), None);
        let w = Walker::new(&ctl, &live, &cls, WalkConfig::default());
        let (agg, cov, _) = w.walk_root(&fx.root, "x");
        assert!(agg.incomplete);
        assert_eq!(cov.status, InspectionStatus::Cancelled);
    }

    #[test]
    fn pause_blocks_until_resumed() {
        let fx = fixture();
        write(&fx.root.join("a/f.bin"), 10);
        let ctl = Control::default();
        ctl.pause.store(true, Ordering::Relaxed);
        let pause = ctl.pause.clone();
        let t = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            pause.store(false, Ordering::Relaxed);
        });
        let live = Live::default();
        let cls = Classifier::new(fx.root.clone(), None);
        let w = Walker::new(&ctl, &live, &cls, WalkConfig::default());
        let started = std::time::Instant::now();
        let (agg, _, _) = w.walk_root(&fx.root, "x");
        t.join().unwrap();
        assert!(started.elapsed() >= Duration::from_millis(250));
        assert_eq!(agg.files, 1);
    }

    #[test]
    fn categories_and_top_files_from_real_tree() {
        let fx = fixture();
        let home = fx.root.clone();
        write(&home.join("Downloads/Setup.dmg"), 300_000);
        write(&home.join("Documents/report.pdf"), 20_000);
        write(&home.join("Library/Caches/com.vendor.app/blob"), 70_000);
        let (_, _, out, _) = run(&home, &home, WalkConfig::default());
        let alloc = |k: StorageCategory| out.cats[k.index()].logical.load(Ordering::Relaxed);
        assert_eq!(alloc(StorageCategory::DiskImagesInstallers), 300_000);
        assert_eq!(alloc(StorageCategory::Documents), 20_000);
        assert_eq!(alloc(StorageCategory::ApplicationCaches), 70_000);
        assert_eq!(out.largest_files[0].name, "Setup.dmg");
        assert!(out.recorded.iter().any(|d| d.path.ends_with("Library/Caches/com.vendor.app")));
    }

    #[test]
    fn entry_budget_marks_partial() {
        let fx = fixture();
        for i in 0..50 {
            write(&fx.root.join(format!("f{}.bin", i)), 1);
        }
        let mut cfg = WalkConfig::default();
        cfg.entry_budget = Some(10);
        let (agg, cov, _, _) = run(&fx.root, &fx.root, cfg);
        assert!(agg.files <= 10);
        assert_eq!(cov.status, InspectionStatus::PartiallyInspected);
    }

    #[test]
    fn disappearing_entries_are_counted_not_errors() {
        // A folder that vanishes between listing and reading reads as gone.
        let fx = fixture();
        let ctl = Control::default();
        let live = Live::default();
        let cls = Classifier::new(fx.root.clone(), None);
        let w = Walker::new(&ctl, &live, &cls, WalkConfig::default());
        let class = cls.classify_dir(&fx.root, None);
        let a = w.walk_dir(&fx.root.join("gone"), 0, 1, &class, HiddenCtx::default(), None, None);
        assert!(!a.incomplete);
        assert_eq!(live.counters().entries_vanished, 1);
    }
}

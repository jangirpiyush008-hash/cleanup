// v4: System Maintenance. A short catalog of supported, individually chosen
// tasks. For each: is it possible here, what is running that stands in the
// way, what it does, whether it can be undone. Then, after a confirmation,
// it runs one allow-listed tool (or MacBot's own code) and checks the result.
//
// Not in the catalog, on purpose: anything needing an administrator
// password, anything touching other apps' databases, switching off system
// protection, and "make my Mac faster" switches.

use crate::history::HistoryState;
use crate::safety::process::ProcessSnapshot;
use crate::safety::tools::{self, Tool};
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct Task {
    pub id: &'static str,
    pub title: &'static str,
    pub what: &'static str,
    pub impact: &'static str,
    /// "nothing-removed" | "trash" | "permanent"
    pub undo: &'static str,
    pub available: bool,
    /// Why it isn't available.
    pub reason: Option<String>,
    /// Apps that must be closed first, and are running.
    pub blocking_apps: Vec<String>,
    /// What a check found, measured or in the tool's own words.
    pub finding: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct TaskResult {
    pub ok: bool,
    pub message: String,
}

struct Def {
    id: &'static str,
    title: &'static str,
    what: &'static str,
    impact: &'static str,
    undo: &'static str,
    mac_only: bool,
    tool: Option<Tool>,
    close: &'static [&'static str],
}

const DEFS: &[Def] = &[
    Def { id: "quicklook", title: "Reset Quick Look previews", what: "Asks macOS to drop its stored Quick Look thumbnails.", impact: "Helps when previews in Finder are wrong or missing. Folders with many pictures show thumbnails a little later the first time.", undo: "nothing-removed", mac_only: true, tool: Some(Tool::QuickLookReset), close: &[] },
    Def { id: "dns", title: "Clear the DNS cache", what: "Clears the name lookups stored for your user.", impact: "Can help when a website moved and your Mac still opens the old address. The system-wide resolver needs an administrator password, so MacBot leaves it alone; restarting clears it too.", undo: "nothing-removed", mac_only: true, tool: Some(Tool::DnsFlush), close: &[] },
    Def { id: "finder", title: "Restart Finder", what: "Closes Finder; macOS opens it again right away.", impact: "Helps when Finder windows or the desktop stop updating. A copy in progress in Finder is interrupted, so let it finish first.", undo: "nothing-removed", mac_only: true, tool: Some(Tool::FinderRestart), close: &[] },
    Def { id: "dock", title: "Refresh Dock and app icons", what: "Restarts the Dock, which loads app icons again.", impact: "Helps when icons are blank or out of date. Minimized windows come back.", undo: "nothing-removed", mac_only: true, tool: Some(Tool::DockRestart), close: &[] },
    Def { id: "window-state", title: "Old saved window positions", what: "Moves window positions of apps you haven't opened for 30 days to the Trash.", impact: "Those apps open without their last windows next time.", undo: "trash", mac_only: true, tool: None, close: &[] },
    Def { id: "macbot-db", title: "Tidy MacBot's own database", what: "Compacts the file that holds MacBot's history and settings, after checking it for damage.", impact: "Frees space left by deleted history. Other apps' databases are never opened.", undo: "nothing-removed", mac_only: false, tool: None, close: &[] },
    Def { id: "brew", title: "Homebrew cleanup", what: "Runs Homebrew's own cleanup: old versions of installed packages and outdated downloads.", impact: "Installed current versions stay. You can't switch back to an older version without downloading it.", undo: "permanent", mac_only: true, tool: Some(Tool::BrewCleanup), close: &[] },
    Def { id: "docker-cache", title: "Docker build cache", what: "Asks Docker to remove build cache that no build is using.", impact: "The next image builds take longer. Containers, images and volumes are not touched.", undo: "permanent", mac_only: false, tool: Some(Tool::DockerBuildCachePrune), close: &[] },
    Def { id: "docker-dangling", title: "Docker untagged images", what: "Asks Docker to remove images that have no name and that no container uses.", impact: "Usually leftovers of rebuilt images. Named images and all volumes are not touched.", undo: "permanent", mac_only: false, tool: Some(Tool::DockerDanglingImagesPrune), close: &[] },
    Def { id: "simulators", title: "Unusable simulators", what: "Asks Xcode to remove simulators whose iOS, watchOS or tvOS version is no longer installed.", impact: "They can't be started any more. Apps and data inside them are removed too.", undo: "permanent", mac_only: true, tool: Some(Tool::SimctlDeleteUnavailable), close: &["Simulator", "Xcode"] },
];

pub fn catalog(history: &HistoryState) -> Vec<Task> {
    use rayon::prelude::*;
    let snap = ProcessSnapshot::take();
    DEFS.par_iter().map(|d| diagnose(d, &snap, history)).collect()
}

fn diagnose(d: &Def, snap: &ProcessSnapshot, history: &HistoryState) -> Task {
    let mut t = Task { id: d.id, title: d.title, what: d.what, impact: d.impact, undo: d.undo, available: false, reason: None, blocking_apps: vec![], finding: None };
    if d.mac_only && !cfg!(target_os = "macos") {
        t.reason = Some("Only on macOS.".into());
        return t;
    }
    if let Some(tool) = d.tool {
        if tools::locate(tool).is_none() {
            t.reason = Some("Not installed on this computer.".into());
            return t;
        }
    }
    t.blocking_apps = d.close.iter().filter(|a| snap.app_running(a).is_some()).map(|a| a.to_string()).collect();
    match d.id {
        "window-state" => {
            let n = old_window_states(&crate::platform::home(), chrono::Utc::now().timestamp()).len();
            if n == 0 {
                t.reason = Some("Nothing older than 30 days.".into());
                return t;
            }
            t.finding = Some(format!("{} app(s)", n));
        }
        "macbot-db" => {
            if let Err(e) = history.with(|_| Ok(())) {
                t.reason = Some(e);
                return t;
            }
        }
        "brew" => match tools::read(Tool::BrewCleanupPreview, &[]) {
            Ok(o) => {
                let last = o.stdout.lines().rev().find(|l| l.contains("would free")).map(|l| l.trim_matches(|c| c == '=' || c == '>' || c == ' ').to_string());
                if last.is_none() {
                    t.reason = Some("Homebrew has nothing to clean up.".into());
                    return t;
                }
                t.finding = last;
            }
            Err(e) => {
                t.reason = Some(e);
                return t;
            }
        },
        "docker-cache" | "docker-dangling" => {
            let r = crate::developer::docker();
            if r.state != "running" {
                t.reason = Some(r.detail.unwrap_or_else(|| "Docker is not running.".into()));
                return t;
            }
            if d.id == "docker-dangling" {
                if r.dangling_images == 0 {
                    t.reason = Some("Docker has no untagged images.".into());
                    return t;
                }
                t.finding = Some(format!("{} image(s)", r.dangling_images));
            } else {
                t.finding = r.rows.iter().find(|x| x.kind == "Build Cache").map(|x| format!("Docker reports {} reclaimable", x.reclaimable));
            }
        }
        "simulators" => {
            let r = crate::developer::simulators(&crate::platform::home());
            let bad: Vec<_> = r.devices.iter().filter(|s| s.unusable).collect();
            if bad.is_empty() {
                t.reason = Some(r.detail.unwrap_or_else(|| "Every simulator can be used.".into()));
                return t;
            }
            t.finding = Some(format!("{} simulator(s), {} MB", bad.len(), bad.iter().map(|s| s.bytes).sum::<u64>() / 1_000_000));
        }
        _ => {}
    }
    t.available = t.blocking_apps.is_empty();
    if !t.available {
        t.reason = Some(format!("Quit {} first.", t.blocking_apps.join(" and ")));
    }
    t
}

fn old_window_states(home: &std::path::Path, now: i64) -> Vec<crate::models::ScanItem> {
    use crate::models::*;
    let mut out = Vec::new();
    for e in std::fs::read_dir(home.join("Library/Saved Application State")).into_iter().flatten().flatten() {
        let p = e.path();
        let name = e.file_name().to_string_lossy().into_owned();
        let Some(app) = name.strip_suffix(".savedState") else { continue };
        if !e.file_type().map_or(false, |t| t.is_dir()) || app.starts_with("com.apple.") {
            continue;
        }
        let Ok(m) = crate::safety::measure::measure_tree(&p) else { continue };
        if m.newest.map_or(true, |t| now - t < 30 * 86_400) {
            continue;
        }
        let mut i = ScanItem::new(p.to_string_lossy().into_owned(), m.logical, format!("Window positions: {}", app), Category::AppLeftover, RiskLevel::SafeToClean, "Not changed for 30 days.", "Put it back from History.", None);
        i.scanner = "System Maintenance".into();
        out.push(i);
    }
    out
}

/// Run one task. `confirmed` must be the task's own id, sent by the
/// confirmation dialog, so a stray call can't start anything.
pub fn run(id: &str, confirmed: &str, history: &HistoryState, rules: &crate::safety::rules::ProtectionRules) -> Result<TaskResult, String> {
    let d = DEFS.iter().find(|d| d.id == id).ok_or("Unknown task.")?;
    if confirmed != d.id {
        return Err("This task needs your confirmation.".into());
    }
    // Checked again now: things change between looking and clicking.
    let t = diagnose(d, &ProcessSnapshot::take(), history);
    if !t.available {
        return Err(t.reason.unwrap_or_else(|| "Not possible right now.".into()));
    }
    let r = match (d.id, d.tool) {
        ("window-state", _) => {
            let mut set = crate::engine::CandidateSet { items: old_window_states(&crate::platform::home(), chrono::Utc::now().timestamp()), ..Default::default() };
            crate::engine::prepare(&mut set, rules, true);
            let auth = crate::safety::authorize::Authorizer::new(rules.clone(), Default::default());
            // Recorded item by item by the engine itself.
            let r = crate::engine::run(set.items, d.title, &auth, history, &crate::engine::SystemTrash, &mut |_| {})?;
            let moved = r.results.iter().filter(|x| matches!(x.outcome, crate::models::DeletionOutcome::MovedToTrash)).count();
            return Ok(TaskResult { ok: moved > 0, message: format!("{} of {} moved to the Trash.", moved, r.results.len()) });
        }
        ("macbot-db", _) => history.with(|h| h.compact()).map(|m| TaskResult { ok: true, message: m }).unwrap_or_else(|e| TaskResult { ok: false, message: e }),
        (_, Some(tool)) => match tools::mutate(tool) {
            Ok(o) if o.ok => TaskResult { ok: true, message: verify(d.id, &o) },
            Ok(o) => TaskResult { ok: false, message: first_line(&o.stderr).unwrap_or_else(|| "It reported an error.".into()) },
            Err(e) => TaskResult { ok: false, message: e },
        },
        _ => return Err("Unknown task.".into()),
    };
    let _ = history.with(|h| h.record_task(d.title, r.ok, &r.message).map_err(|e| e.to_string()));
    Ok(r)
}

fn first_line(s: &str) -> Option<String> {
    s.lines().map(str::trim).find(|l| !l.is_empty()).map(|l| l.chars().take(300).collect())
}

/// What can be said afterwards: a check where one is possible, otherwise
/// the tool's own words, never more than that.
fn verify(id: &str, o: &tools::Output) -> String {
    let back = |app: &str| {
        for _ in 0..20 {
            std::thread::sleep(std::time::Duration::from_millis(250));
            if ProcessSnapshot::take().app_running(app).is_some() {
                return format!("{} is running again.", app);
            }
        }
        format!("{} was closed but is not back yet. Click its icon in the Dock, or log out and in.", app)
    };
    match id {
        "finder" => back("Finder"),
        "dock" => back("Dock"),
        "docker-cache" | "docker-dangling" => o.stdout.lines().rev().find(|l| l.contains("reclaimed") || l.starts_with("Total")).map(|l| format!("Docker says: {}", l.trim())).unwrap_or_else(|| "Docker finished.".into()),
        "brew" => o.stdout.lines().rev().find(|l| l.contains("freed")).map(|l| l.trim_matches(|c| c == '=' || c == '>' || c == ' ').to_string()).unwrap_or_else(|| "Homebrew finished.".into()),
        "simulators" => {
            let left = crate::developer::simulators(&crate::platform::home()).devices.iter().filter(|s| s.unusable).count();
            if left == 0 { "No unusable simulators are left.".into() } else { format!("{} could not be removed.", left) }
        }
        _ => "macOS accepted the request.".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::History;

    fn hist() -> HistoryState {
        HistoryState { store: std::sync::Mutex::new(Some(History::in_memory().unwrap())), error: None }
    }

    #[test]
    fn every_task_is_explained_and_permanent_ones_say_so() {
        for d in DEFS {
            assert!(d.what.len() > 20 && d.impact.len() > 20, "{}", d.id);
            assert!(["nothing-removed", "trash", "permanent"].contains(&d.undo));
            let text = format!("{} {}", d.what, d.impact).to_lowercase();
            assert!(!text.contains("faster") && !text.contains("speed up"), "{} makes a speed claim", d.id);
        }
    }

    #[test]
    fn nothing_runs_without_its_own_confirmation() {
        let h = hist();
        assert!(run("dns", "", &h, &Default::default()).unwrap_err().contains("confirmation"));
        assert!(run("dns", "finder", &h, &Default::default()).is_err());
        assert!(run("nope", "nope", &h, &Default::default()).is_err());
        assert!(h.with(|h| h.sessions(9).map_err(|e| e.to_string())).unwrap().is_empty());
    }

    #[test]
    fn own_database_task_works_and_is_recorded() {
        let h = hist();
        assert!(run("macbot-db", "macbot-db", &h, &Default::default()).unwrap().ok);
        let s = h.with(|h| h.sessions(9).map_err(|e| e.to_string())).unwrap();
        assert_eq!((s.len(), s[0].kind.as_str()), (1, "maintenance"));
    }

    #[test]
    fn window_states_need_30_quiet_days_and_skip_apple() {
        let home = std::env::temp_dir().join(format!("mc-ws-{}", uuid::Uuid::new_v4()));
        for a in ["com.acme.A.savedState", "com.apple.finder.savedState", "notes"] {
            let d = home.join("Library/Saved Application State").join(a);
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join("windows.plist"), b"x").unwrap();
        }
        let now = chrono::Utc::now().timestamp();
        assert!(old_window_states(&home, now).is_empty());
        let f = old_window_states(&home, now + 40 * 86_400);
        assert_eq!(f.len(), 1);
        assert!(f[0].path.ends_with("com.acme.A.savedState"));
        std::fs::remove_dir_all(home).unwrap();
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_quicklook_and_dns_tools_answer() {
        let h = hist();
        for id in ["quicklook", "dns"] {
            let r = run(id, id, &h, &Default::default()).unwrap();
            eprintln!("{}: {:?}", id, r);
            assert!(r.ok, "{}: {}", id, r.message);
        }
    }
}

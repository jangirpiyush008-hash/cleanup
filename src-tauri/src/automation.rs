// v4: Automation. Optional checks that run on a schedule while MacBot is
// open, and if the user wants, while it is closed (background.rs). All of them only look and leave a note; none can remove anything.
// This module has no way to: it never touches the deletion engine or a
// mutating tool (a test holds it to that).
//
// Everything is off until switched on.

use crate::commands::{report_ctx, DiscoveryState};
use crate::history::HistoryState;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Automation {
    /// Tell me when free space falls below this percentage.
    pub disk_space: bool,
    pub disk_percent: u8,
    /// Remind me to scan after this many days.
    pub reminder: bool,
    pub reminder_days: u16,
    /// Measure storage and report growth and large new files.
    pub storage: bool,
    pub storage_days: u16,
    /// Review developer caches and build output.
    pub developer: bool,
    pub developer_days: u16,
}

impl Default for Automation {
    fn default() -> Self {
        Self { disk_space: false, disk_percent: 10, reminder: false, reminder_days: 14, storage: false, storage_days: 30, developer: false, developer_days: 7 }
    }
}

impl Automation {
    pub fn sanitized(mut self) -> Self {
        self.disk_percent = self.disk_percent.clamp(1, 50);
        self.reminder_days = self.reminder_days.clamp(1, 365);
        self.storage_days = self.storage_days.clamp(1, 365);
        self.developer_days = self.developer_days.clamp(1, 365);
        self
    }

    /// (enabled, seconds between runs)
    fn plan(&self, t: &str) -> (bool, i64) {
        const DAY: i64 = 86_400;
        match t {
            "disk-space" => (self.disk_space, 3600),
            "reminder" => (self.reminder, self.reminder_days as i64 * DAY),
            "storage" => (self.storage, self.storage_days as i64 * DAY),
            "developer" => (self.developer, self.developer_days as i64 * DAY),
            _ => (false, i64::MAX),
        }
    }
}

pub const TASKS: &[&str] = &["disk-space", "reminder", "storage", "developer"];

#[derive(Debug, Clone, Serialize)]
pub struct TaskStatus {
    pub id: String,
    pub enabled: bool,
    pub last_run: Option<i64>,
    pub next_run: Option<i64>,
}

/// When was it last due from? A task just switched on starts counting then.
type Runs = HashMap<String, i64>;

pub fn status(cfg: &Automation, runs: &Runs) -> Vec<TaskStatus> {
    TASKS
        .iter()
        .map(|t| {
            let (enabled, every) = cfg.plan(t);
            let last = runs.get(*t).copied();
            TaskStatus { id: t.to_string(), enabled, last_run: last, next_run: enabled.then(|| last.unwrap_or(0).saturating_add(every)) }
        })
        .collect()
}

pub fn due(cfg: &Automation, runs: &Runs, now: i64) -> Vec<&'static str> {
    TASKS
        .iter()
        .copied()
        .filter(|t| {
            let (on, every) = cfg.plan(t);
            // A clock set back must not silence a task for years.
            on && runs.get(*t).map_or(true, |l| now - l >= every || *l > now + 86_400)
        })
        .collect()
}

pub fn read(history: &HistoryState) -> Result<(Automation, Runs), String> {
    history.with(|h| Ok((h.setting::<Automation>("automation")?, h.setting::<Runs>("automation.runs")?)))
}

/// Started once with the app. Looks once a minute whether something is due.
pub fn start(app: tauri::AppHandle) {
    std::thread::spawn(move || {
        use tauri::{Emitter, Manager};
        std::thread::sleep(std::time::Duration::from_secs(20)); // let the app settle
        loop {
            run_due(&app.state::<HistoryState>(), &app.state::<DiscoveryState>(), &mut |t, title, _| {
                let _ = app.emit("mc:notice", serde_json::json!({ "task": t, "title": title }));
            });
            std::thread::sleep(std::time::Duration::from_secs(60));
        }
    });
}

/// Run whatever is due, once. `tell` hears about each new note.
pub fn run_due(history: &HistoryState, dstate: &DiscoveryState, tell: &mut dyn FnMut(&str, &str, &str)) {
    let Ok((cfg, mut runs)) = read(history) else { return };
    for t in due(&cfg, &runs, chrono::Utc::now().timestamp()) {
        // Recorded first: a check that crashes doesn't repeat every minute.
        runs.insert(t.into(), chrono::Utc::now().timestamp());
        if history.with(|h| h.set_setting("automation.runs", &runs)).is_err() {
            break;
        }
        if let Some((title, detail, sev)) = check(t, &cfg, history, dstate) {
            // The same low-space note every hour helps nobody.
            let repeat = history.with(|h| h.notices(20).map_err(|e| e.to_string())).map_or(false, |n| {
                n.iter().find(|n| n.task == t).map_or(false, |n| n.title == title && !n.seen)
            });
            if !repeat {
                let _ = history.with(|h| h.add_notice(t, &title, &detail, sev).map_err(|e| e.to_string()));
                tell(t, &title, &detail);
            }
        }
    }
}

fn gb(b: u64) -> String {
    let v = b as f64 / (1024.0 * 1024.0 * 1024.0);
    if v >= 1.0 { format!("{:.1} GB", v) } else { format!("{:.0} MB", v * 1024.0) }
}

/// One read-only check. Returns a note, or None when there is nothing to say.
pub fn check(task: &str, cfg: &Automation, history: &HistoryState, dstate: &DiscoveryState) -> Option<(String, String, &'static str)> {
    let cancel = || Arc::new(AtomicBool::new(false));
    match task {
        "disk-space" => {
            let v = crate::platform::home_volume_stats();
            low_space(v.free, v.total, cfg.disk_percent)
        }
        "reminder" => Some((
            "Time for a look".into(),
            format!("You asked for a reminder every {} days. A scan only reads; you decide what goes.", cfg.reminder_days),
            "info",
        )),
        "storage" => {
            use crate::discovery::walker::{Control, Live};
            use crate::models::{DiscoveryRequest, PerformanceMode};
            let ctl = Control { cancel: cancel(), pause: Arc::new(AtomicBool::new(false)), throttle: None };
            let req = DiscoveryRequest { performance: PerformanceMode::LowResource, ..Default::default() };
            let out = crate::discovery::run(&req, None, &ctl, &Live::default(), &crate::platform::home());
            dstate.set_index(out.index);
            dstate.remember(&out.report, history);
            let g = history.with(|h| h.growth(1).map_err(|e| e.to_string())).ok()?;
            let mut d = format!("Measured {}.", gb(out.report.overview.measured_bytes));
            for f in g.folders.iter().filter(|f| f.delta > 500 * 1024 * 1024).take(3) {
                d += &format!(" {} grew by {}.", f.path, gb(f.delta as u64));
            }
            let week = chrono::Utc::now().timestamp() - cfg.storage_days as i64 * 86_400;
            let new: Vec<_> = out.report.largest_files.iter().filter(|f| f.allocated_bytes >= 1 << 30 && f.modified.map_or(false, |m| m >= week)).collect();
            if !new.is_empty() {
                d += &format!(" {} file(s) over 1 GB changed since the last check, the largest is {}.", new.len(), new[0].name);
            }
            Some(("Storage analysis is ready".into(), d, "info"))
        }
        "developer" => {
            let ctx = report_ctx(cancel());
            let home = crate::platform::home();
            let extra: Vec<String> = history.with(|h| h.setting("project_folders")).unwrap_or_default();
            let mut roots = crate::developer::default_roots(&home);
            roots.extend(extra.iter().map(Into::into));
            let found = crate::developer::find_artifacts(&ctx, &roots);
            let caches: u64 = crate::developer::usage(&ctx, &home).iter().flat_map(|t| &t.parts).filter(|p| p.role == "cache").map(|p| p.bytes).sum();
            let old = chrono::Utc::now().timestamp() - 90 * 86_400;
            let review: Vec<_> = found.iter().filter(|i| i.risk == crate::models::RiskLevel::Review).collect();
            let stale = review.iter().filter(|i| i.modified.map_or(false, |m| m < old)).count();
            (caches > 0 || !review.is_empty()).then(|| {
                (
                    "Developer review is ready".into(),
                    format!("Tool caches use {}. {} build folder(s) use {}; {} of them have not changed for 90 days.", gb(caches), review.len(), gb(review.iter().map(|i| i.size).sum()), stale),
                    "info",
                )
            })
        }
        _ => None,
    }
}

fn low_space(free: u64, total: u64, percent: u8) -> Option<(String, String, &'static str)> {
    (total > 0 && free.saturating_mul(100) < total.saturating_mul(percent as u64)).then(|| {
        ("Free space is low".into(), format!("{} of {} is free, below the {}% you set.", gb(free), gb(total), percent), "warning")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_is_off_by_default() {
        assert!(due(&Automation::default(), &Runs::new(), 1_700_000_000).is_empty());
    }

    #[test]
    fn schedule() {
        let c = Automation { reminder: true, disk_space: true, ..Default::default() };
        let now = 1_700_000_000;
        assert_eq!(due(&c, &Runs::new(), now), ["disk-space", "reminder"]);
        let r = Runs::from([("disk-space".into(), now - 10), ("reminder".into(), now - 15 * 86_400)]);
        assert_eq!(due(&c, &r, now), ["reminder"]);
        assert_eq!(status(&c, &r)[0].next_run, Some(now - 10 + 3600));
        assert_eq!(due(&c, &Runs::from([("disk-space".into(), now), ("reminder".into(), now + 90 * 86_400)]), now), ["reminder"], "clock was set back");
    }

    #[test]
    fn threshold_uses_real_numbers_only() {
        assert!(low_space(5, 100, 10).is_some());
        assert!(low_space(10, 100, 10).is_none());
        assert!(low_space(0, 0, 10).is_none(), "unknown capacity is not low space");
    }

    #[test]
    fn a_due_check_runs_once_and_leaves_one_note() {
        let h = HistoryState { store: std::sync::Mutex::new(Some(crate::history::History::in_memory().unwrap())), error: None };
        h.with(|h| h.set_setting("automation", &Automation { reminder: true, ..Default::default() })).unwrap();
        let mut told = Vec::new();
        for _ in 0..2 {
            run_due(&h, &DiscoveryState::default(), &mut |t, _, _| told.push(t.to_string()));
        }
        assert_eq!(told, ["reminder"]);
        assert_eq!(h.with(|h| h.notices(9).map_err(|e| e.to_string())).unwrap().len(), 1);
    }

    /// Scheduled work must stay unable to remove anything.
    #[test]
    fn has_no_path_to_deletion() {
        let src = include_str!("automation.rs").split("#[cfg(test)]").next().unwrap();
        for word in ["engine", "Authorizer", "move_to_trash", "maintenance", "tools::", "remove_file", "remove_dir", "fs::rename", "Command"] {
            let code: String = src.lines().filter(|l| !l.trim_start().starts_with("//")).collect();
            assert!(!code.contains(word), "automation.rs uses {}", word);
        }
    }

    #[test]
    fn developer_check_changes_nothing() {
        let h = HistoryState { store: std::sync::Mutex::new(Some(crate::history::History::in_memory().unwrap())), error: None };
        let _ = check("developer", &Automation::default(), &h, &DiscoveryState::default());
        assert!(h.with(|h| h.sessions(5).map_err(|e| e.to_string())).unwrap().is_empty());
    }
}

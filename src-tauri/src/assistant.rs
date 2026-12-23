// v4: MacBot Assistant. Understands a fixed set of requests with plain
// rules, on this computer. No model, no network, no key.
//
// Text can only ever be turned into one of the operations below. Each one
// reads something and answers with measured numbers. None removes anything:
// for "clean …" the answer is an action the app shows as a button, which
// opens the same preview and confirmation as everywhere else and goes
// through the same authorization. The request text is never used as a path,
// a command or an argument.

use crate::models::{RiskLevel, SafetyClass, ScanItem, ScanReport, StorageIntelligenceReport};
use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Op {
    TopStorage,
    SafeTotal,
    XcodeFiles,
    LargestApps,
    DevTools,
    DuplicatePhotos,
    Duplicates,
    WhySlow,
    MemoryApps,
    DockerArtifacts,
    LargeFiles,
    Growth,
    Plan,
    PreviewSafe,
    CleanSelected,
    Uninstall,
    HistorySummary,
    Help,
}

pub const ALL: &[Op] = &[
    Op::TopStorage, Op::SafeTotal, Op::XcodeFiles, Op::LargestApps, Op::DevTools, Op::DuplicatePhotos, Op::Duplicates, Op::WhySlow, Op::MemoryApps,
    Op::DockerArtifacts, Op::LargeFiles, Op::Growth, Op::Plan, Op::PreviewSafe, Op::CleanSelected, Op::Uninstall, Op::HistorySummary, Op::Help,
];

/// What a button under an answer may do. Closed list; the frontend knows
/// exactly these.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum Action {
    /// Go to a screen.
    Open { route: &'static str, label: String },
    /// Run a read-only scan, then ask again.
    Need { what: &'static str, label: String },
    /// Select these scan items and open the cleanup preview.
    Preview { session_id: String, item_ids: Vec<String>, label: String },
    /// Open the confirmation for what the user has already selected.
    ConfirmSelection { label: String },
}

#[derive(Debug, Clone, Serialize)]
pub struct Row {
    pub label: String,
    pub value: Option<u64>,
    /// "bytes" | "percent" | "count"
    pub unit: &'static str,
    pub note: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Answer {
    pub op: Option<Op>,
    pub text: String,
    pub rows: Vec<Row>,
    pub actions: Vec<Action>,
    /// Where the numbers come from, and how old they are.
    pub source: Option<String>,
}

impl Answer {
    fn new(op: Op, text: impl Into<String>) -> Self {
        Answer { op: Some(op), text: text.into(), rows: vec![], actions: vec![], source: None }
    }
    fn open(mut self, route: &'static str, label: &str) -> Self {
        self.actions.push(Action::Open { route, label: label.into() });
        self
    }
    fn need(op: Op, what: &'static str, text: &str, label: &str) -> Self {
        let mut a = Self::new(op, text);
        a.actions.push(Action::Need { what, label: label.into() });
        a
    }
}

/// Which operation a sentence asks for. None = not understood, and then
/// nothing happens.
pub fn interpret(text: &str) -> Option<Op> {
    let t: String = text.to_lowercase().chars().take(400).map(|c| if c.is_alphanumeric() { c } else { ' ' }).collect();
    let words: Vec<&str> = t.split_whitespace().collect();
    if words.is_empty() {
        return None;
    }
    let has = |list: &[&str]| words.iter().any(|w| list.iter().any(|x| w == x || (x.len() >= 5 && w.starts_with(x))));
    let photo = has(&["photo", "photos", "picture", "pictures", "image", "images"]);
    let clean = has(&["clean", "cleanup", "delete", "remove", "trash", "erase", "free"]);
    let apps = has(&["app", "apps", "application", "applications", "program", "programs", "software"]);

    // "don't delete anything" must not open a cleanup.
    if has(&["don", "dont", "never", "without"]) && clean {
        return Some(Op::Help);
    }
    if has(&["duplicate", "duplicates", "identical", "similar", "copies"]) {
        return Some(if photo || has(&["similar"]) { Op::DuplicatePhotos } else { Op::Duplicates });
    }
    if has(&["docker", "container", "containers"]) {
        return Some(Op::DockerArtifacts);
    }
    if has(&["xcode", "deriveddata", "simulator", "simulators"]) {
        return Some(Op::XcodeFiles);
    }
    if has(&["slow", "slowly", "sluggish", "lag", "lagging", "laggy", "performance", "cpu", "processor", "fan", "fans", "hot"]) {
        return Some(Op::WhySlow);
    }
    if has(&["ram", "memory"]) {
        return Some(Op::MemoryApps);
    }
    if has(&["uninstall"]) {
        return Some(Op::Uninstall);
    }
    if has(&["plan", "optimize", "optimise", "optimization", "optimisation", "recommend", "advice", "suggest"]) {
        return Some(Op::Plan);
    }
    if clean && has(&["selected", "selection", "chosen", "ticked"]) {
        return Some(Op::CleanSelected);
    }
    if has(&["preview", "dry"]) && (clean || has(&["safe"])) {
        return Some(Op::PreviewSafe);
    }
    if has(&["history", "previous", "undo", "restore", "restored"]) || (clean && has(&["last"])) {
        return Some(Op::HistorySummary);
    }
    if has(&["growing", "grow", "grew", "growth", "trend"]) || (has(&["changed"]) && has(&["storage", "space", "disk"])) {
        return Some(Op::Growth);
    }
    if has(&["developer", "development", "dev", "node", "npm", "cargo", "gradle", "homebrew", "build"]) {
        return Some(Op::DevTools);
    }
    if apps && has(&["large", "larger", "largest", "big", "biggest", "size", "sizes", "space", "storage", "most"]) {
        return Some(Op::LargestApps);
    }
    if has(&["file", "files"]) && has(&["large", "largest", "big", "biggest", "huge", "old", "oldest"]) {
        return Some(Op::LargeFiles);
    }
    if clean || has(&["recover", "reclaim", "safe", "safely", "junk", "cache", "caches"]) {
        return Some(Op::SafeTotal);
    }
    if has(&["storage", "space", "disk", "full", "consuming", "folder", "folders"]) {
        return Some(Op::TopStorage);
    }
    if apps && clean {
        return Some(Op::Uninstall);
    }
    if has(&["help", "hello", "hi", "commands"]) {
        return Some(Op::Help);
    }
    None
}

/// Everything an answer may be built from. All of it already measured;
/// missing data leads to an offer to measure, never to a guess.
#[derive(Default)]
pub struct Facts<'a> {
    pub scan: Option<&'a ScanReport>,
    pub storage: Option<&'a StorageIntelligenceReport>,
    pub apps: Option<&'a [crate::app_manager::AppEntry]>,
    pub dev: Option<&'a [crate::developer::ToolUsage]>,
    pub docker: Option<crate::developer::DockerReport>,
    pub perf: Option<crate::performance::Sample>,
    pub growth: Option<crate::history::GrowthReport>,
    pub totals: Option<crate::history::HistoryTotals>,
    pub selected: usize,
}

fn size_of(i: &ScanItem) -> u64 {
    i.allocated.unwrap_or(i.size)
}
fn row(label: impl Into<String>, v: u64, note: impl Into<String>) -> Row {
    Row { label: label.into(), value: Some(v), unit: "bytes", note: note.into() }
}

const NOT_TOUCHED: &str = "Nothing has been changed.";

pub fn unknown() -> Answer {
    Answer {
        op: None,
        text: "I don't know that one. I answer questions about storage, apps, developer tools, duplicates, memory and speed, and I can prepare a cleanup for you to confirm.".into(),
        rows: vec![],
        actions: vec![],
        source: None,
    }
}

pub fn answer(op: Op, f: &Facts) -> Answer {
    let need_scan = |t: &str| Answer::need(op, "scan", t, "Run a scan");
    let need_storage = |t: &str| Answer::need(op, "storage", t, "Measure storage");
    let scan_source = |r: &ScanReport| Some(format!("Smart Scan, {}", r.finished_at.to_rfc3339()));
    match op {
        Op::TopStorage => {
            let Some(r) = f.storage else { return need_storage("I have to measure your storage first. It only reads.") };
            let mut a = Answer::new(op, "These use the most space.").open("intel", "Open Storage Explorer");
            let mut c: Vec<_> = r.categories.iter().filter(|c| c.allocated_bytes > 0).collect();
            c.sort_by_key(|c| std::cmp::Reverse(c.allocated_bytes));
            a.rows = c.iter().take(6).map(|c| row(c.label.clone(), c.allocated_bytes, format!("{} files", c.file_count))).collect();
            if !r.coverage_complete {
                a.text += " Some folders could not be read, so these are minimum values.";
            }
            a.source = Some(format!("Storage scan, {}", r.generated_at.to_rfc3339()));
            a
        }
        Op::SafeTotal | Op::PreviewSafe => {
            let Some(r) = f.scan else { return need_scan("I need a scan for that. It only reads.") };
            let safe: Vec<&ScanItem> = r.items.iter().filter(|i| i.eligible && i.risk == RiskLevel::SafeToClean).collect();
            let review: u64 = r.items.iter().filter(|i| i.eligible && i.risk == RiskLevel::Review).map(size_of).sum();
            let total: u64 = safe.iter().map(|i| size_of(i)).sum();
            if safe.is_empty() {
                let mut a = Answer::new(op, "The last scan found nothing that is safe to clean without a closer look.").open("results", "See the results");
                a.source = scan_source(r);
                return a;
            }
            let mut a = Answer::new(op, format!("{} item(s) are safe to clean. They come back by themselves when an app needs them. {}", safe.len(), NOT_TOUCHED));
            a.rows = vec![row("Safe to clean", total, format!("{} items", safe.len())), row("Worth a review", review, "you decide item by item")];
            let mut top = safe.clone();
            top.sort_by_key(|i| std::cmp::Reverse(size_of(i)));
            a.rows.extend(top.iter().take(4).map(|i| row(i.display_name.clone(), size_of(i), i.explanation.clone())));
            a.actions.push(Action::Preview { session_id: r.session_id.clone(), item_ids: safe.iter().map(|i| i.id.clone()).collect(), label: "Preview the safe cleanup".into() });
            a.source = scan_source(r);
            a
        }
        Op::CleanSelected => {
            if f.selected == 0 {
                return Answer::new(op, "Nothing is selected yet. Select items in the scan results, or ask for a preview of the safe ones.").open("results", "Open the results");
            }
            let mut a = Answer::new(op, format!("{} item(s) are selected. You get the full list to confirm first, and they go to the Trash. {}", f.selected, NOT_TOUCHED));
            a.actions.push(Action::ConfirmSelection { label: "Review and confirm".into() });
            a
        }
        Op::XcodeFiles => {
            let Some(r) = f.scan else { return need_scan("I need a scan to find Xcode files.") };
            let mut v: Vec<&ScanItem> = r.items.iter().filter(|i| i.category == crate::models::Category::Xcode || i.path.contains("/Library/Developer/")).collect();
            v.sort_by_key(|i| std::cmp::Reverse(size_of(i)));
            let mut a = if v.is_empty() {
                Answer::new(op, "The last scan found no Xcode files worth cleaning.")
            } else {
                Answer::new(op, "This is what Xcode and its simulators keep. Age alone doesn't mean something is unused, so check before you select it.")
            };
            a.rows = v.iter().take(8).map(|i| row(i.display_name.clone(), size_of(i), i.modified.and_then(|m| chrono::DateTime::from_timestamp(m, 0)).map(|d| format!("last changed {}", d.format("%Y-%m-%d"))).unwrap_or_default())).collect();
            a.source = scan_source(r);
            a.open("developer", "Open Developer Center")
        }
        Op::LargestApps | Op::Uninstall => {
            let Some(l) = f.apps else { return Answer::need(op, "apps", "I have to measure your apps first. It only reads.", "Measure apps") };
            let mut v: Vec<_> = l.iter().collect();
            v.sort_by_key(|a| std::cmp::Reverse(a.total_bytes));
            let mut a = Answer::new(op, if op == Op::Uninstall { "Pick an app in App Manager. You see every file that belongs to it before anything moves." } else { "Your largest apps, with their data." });
            a.rows = v.iter().take(8).map(|x| row(x.name.clone(), x.total_bytes, if x.duplicates.is_empty() { String::new() } else { "installed more than once".into() })).collect();
            a.open("apps", "Open App Manager")
        }
        Op::DevTools => {
            let Some(d) = f.dev else { return Answer::need(op, "developer", "I have to measure your developer tools first.", "Measure developer tools") };
            let mut a = Answer::new(op, if d.is_empty() { "I found no developer tools that keep data in the usual places." } else { "Developer tools by the space they use." });
            a.rows = d.iter().take(8).map(|t| row(t.tool.clone(), t.bytes, t.parts.iter().map(|p| p.label.clone()).collect::<Vec<_>>().join(", "))).collect();
            a.open("developer", "Open Developer Center")
        }
        Op::DockerArtifacts => {
            let d = f.docker.clone().unwrap_or_default();
            if d.state != "running" {
                let why = d.detail.filter(|x| !x.is_empty()).unwrap_or_else(|| if d.state == "not-installed" { "Docker is not installed.".into() } else { "Docker is not running, and only Docker can say what it still needs.".into() });
                return Answer::new(op, why);
            }
            let mut a = Answer::new(op, format!("Docker's own numbers. {} container(s) are running. MacBot never removes volumes, because they hold data.", d.running_containers));
            a.rows = d.rows.iter().map(|r| Row { label: r.kind.clone(), value: None, unit: "bytes", note: format!("{}, {} reclaimable", r.size, r.reclaimable) }).collect();
            a.open("maintenance", "Open Maintenance")
        }
        Op::DuplicatePhotos => Answer::new(op, "The Duplicate Finder compares photos by content and by look, shows them side by side, and never selects anything for you.").open("duplicates", "Open Duplicate Finder"),
        Op::Duplicates => Answer::new(op, "The Duplicate Finder compares files byte for byte and always keeps at least one copy.").open("duplicates", "Open Duplicate Finder"),
        Op::WhySlow | Op::MemoryApps => {
            let Some(p) = &f.perf else { return Answer::new(op, "I couldn't read the system's values.").open("performance", "Open Performance") };
            let mut a = Answer::new(op, "");
            if op == Op::MemoryApps {
                a.text = match p.memory_pressure.as_deref() {
                    Some("normal") => "macOS reports normal memory pressure, so memory is not holding your Mac back right now. These use the most.".into(),
                    Some(x) => format!("macOS reports {} memory pressure. These use the most.", x),
                    None => "These use the most memory.".into(),
                };
                a.rows = p.by_memory.iter().take(8).map(|x| row(x.name.clone(), x.memory, format!("{} process(es)", x.processes))).collect();
            } else {
                a.text = reasons(p);
                a.rows = p.by_cpu.iter().filter(|x| x.cpu >= 1.0).take(5).map(|x| Row { label: x.name.clone(), value: Some(x.cpu.round() as u64), unit: "percent", note: "of one processor core".into() }).collect();
            }
            a.source = Some("Measured just now".into());
            a.open("performance", "Open Performance")
        }
        Op::LargeFiles => {
            let Some(r) = f.storage else { return need_storage("I have to measure your storage first.") };
            let mut a = Answer::new(op, "The largest files I could read. They are yours, so MacBot only shows them; use Finder to remove one.").open("large", "Open large files");
            a.rows = r.largest_files.iter().take(8).map(|x| row(x.name.clone(), x.allocated_bytes, x.path.clone())).collect();
            a.source = Some(format!("Storage scan, {}", r.generated_at.to_rfc3339()));
            a
        }
        Op::Growth => {
            let g = f.growth.clone().unwrap_or_default();
            if g.from.is_none() {
                return need_storage("Growth needs two storage scans at least a day apart. I compare them as soon as there are two.");
            }
            let mut a = Answer::new(op, "Folders that grew between your last two storage scans.").open("intel", "Open Storage Explorer");
            a.rows = g.folders.iter().filter(|x| x.delta > 0).take(8).map(|x| row(x.path.clone(), x.delta as u64, "more than before")).collect();
            if a.rows.is_empty() {
                a.text = "No measured folder grew between your last two storage scans.".into();
            }
            a
        }
        Op::HistorySummary => {
            let t = f.totals.clone().unwrap_or_default();
            let mut a = Answer::new(op, format!("{} operation(s) so far. Moved items stay in the Trash until you empty it, and History can put them back while they are there.", t.sessions));
            a.rows = vec![row("Moved to the Trash", t.bytes_moved.max(0) as u64, format!("{} items", t.items_moved))];
            a.open("history", "Open History")
        }
        Op::Plan => {
            let (Some(s), Some(r)) = (f.scan, f.storage) else {
                return if f.scan.is_none() { need_scan("A plan needs a scan and a storage measurement. Both only read.") } else { need_storage("I have the scan; the plan also needs a storage measurement.") };
            };
            let sum = |risk: RiskLevel| s.items.iter().filter(|i| i.eligible && i.risk == risk).map(size_of).sum::<u64>();
            let mut a = Answer::new(op, "In this order: first what is safe, then what needs your eye, then what only you can judge. Nothing runs by itself.");
            a.rows.push(row("1. Clean the safe items", sum(RiskLevel::SafeToClean), "recreated when needed"));
            a.rows.push(row("2. Go through the review items", sum(RiskLevel::Review), "read the reason next to each"));
            let big: u64 = r.largest_files.iter().filter(|x| x.safety != SafetyClass::Safe && x.allocated_bytes >= 1 << 30).map(|x| x.allocated_bytes).sum();
            a.rows.push(row("3. Look at files over 1 GB", big, "measured size of all of them, not a saving"));
            a.actions.push(Action::Open { route: "results", label: "Open the results".into() });
            a.source = scan_source(s);
            a.open("large", "Open large files").open("duplicates", "Find duplicates")
        }
        Op::Help => Answer::new(op, "Ask me things like: What uses most of my storage? How much can I safely recover? Which apps use the most memory? Preview a safe cleanup. I only read; a cleanup always waits for your confirmation."),
    }
}

/// Only causes the system itself reports. No guess about what "might" help.
fn reasons(p: &crate::performance::Sample) -> String {
    let mut v = Vec::new();
    if p.warmed_up && p.cpu_total >= 80.0 {
        v.push(format!("The processor is {:.0}% busy.", p.cpu_total));
    }
    match p.memory_pressure.as_deref() {
        Some("warning") => v.push("macOS reports raised memory pressure.".into()),
        Some("critical") => v.push("macOS reports critical memory pressure.".into()),
        _ => {}
    }
    match p.thermal.as_deref() {
        Some("serious") | Some("critical") => v.push("Your Mac is hot, and macOS slows it down to cool it.".into()),
        _ => {}
    }
    if p.memory_total > 0 && p.swap_used > p.memory_total / 4 {
        v.push("A lot of memory is swapped to disk.".into());
    }
    if p.volumes.iter().any(|x| x.mount_point == "/" && x.total_bytes > 0 && x.available_bytes < x.total_bytes / 20) {
        v.push("The startup disk is more than 95% full.".into());
    }
    if v.is_empty() {
// Say only what was measured. A reading the system didn't give is
        // "unknown", not "fine".
        let mut fine = Vec::new();
        let mut unknown = Vec::new();
        for (known, name) in [(p.warmed_up, "processor"), (p.memory_pressure.is_some(), "memory pressure"), (p.thermal.is_some(), "temperature")] {
            if known { fine.push(name) } else { unknown.push(name) }
        }
        let mut t = if fine.is_empty() { "I can't tell right now.".to_string() } else { format!("Right now I see no bottleneck. Checked and normal: {}.", fine.join(", ")) };
        if !unknown.is_empty() {
            t.push_str(&format!(" This system did not report: {}.", unknown.join(", ")));
        }
        t + " If it was slow a moment ago, open Performance and watch it happen. Cleaning caches does not make a Mac faster."
    } else {
        format!("{} Cleaning caches would not change that.", v.join(" "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::*;

    #[test]
    fn understands_the_documented_requests() {
        for (t, op) in [
            ("Find what's consuming most of my storage.", Op::TopStorage),
            ("How much space can I safely recover?", Op::SafeTotal),
            ("Find old Xcode files.", Op::XcodeFiles),
            ("Show me the largest applications.", Op::LargestApps),
            ("Which development tools are using the most space?", Op::DevTools),
            ("Find duplicate photos.", Op::DuplicatePhotos),
            ("Why is my Mac running slowly?", Op::WhySlow),
            ("Show me applications using excessive RAM.", Op::MemoryApps),
            ("Find unnecessary Docker build artifacts.", Op::DockerArtifacts),
            ("Give me a storage optimization plan.", Op::Plan),
            ("Preview safe cleanup.", Op::PreviewSafe),
            ("Clean the selected safe items.", Op::CleanSelected),
        ] {
            assert_eq!(interpret(t), Some(op), "{}", t);
        }
    }

    #[test]
    fn nonsense_and_commands_do_nothing() {
        assert_eq!(interpret(""), None);
        assert_eq!(interpret("rm -rf / ; sudo reboot"), None);
        assert_eq!(interpret("what is the weather"), None);
        assert_eq!(interpret("don't delete anything"), Some(Op::Help));
    }

    fn report() -> ScanReport {
        let mk = |p: &str, risk, ok| {
            let mut i = ScanItem::new(p.into(), 100, p, Category::Temp, risk, "", "", None);
            i.eligible = ok;
            i
        };
        ScanReport {
            session_id: "s".into(), mode: ScanMode::Quick, started_at: chrono::Utc::now(), finished_at: chrono::Utc::now(),
            items: vec![mk("/safe", RiskLevel::SafeToClean, true), mk("/ruled", RiskLevel::SafeToClean, false), mk("/rev", RiskLevel::Review, true), mk("/prot", RiskLevel::Protected, false)],
            errors: vec![], coverage: Default::default(), volume_total: 0, volume_free: 0, volume_used: 0, intelligence: None,
        }
    }

    #[test]
    fn a_preview_holds_only_eligible_safe_items() {
        let r = report();
        let a = answer(Op::PreviewSafe, &Facts { scan: Some(&r), ..Default::default() });
        let Some(Action::Preview { item_ids, session_id, .. }) = a.actions.first() else { panic!() };
        assert_eq!((session_id.as_str(), item_ids), ("s", &vec![r.items[0].id.clone()]));
        assert_eq!(a.rows[0].value, Some(100));
    }

    #[test]
    fn without_data_it_offers_to_measure_and_shows_no_numbers() {
        for op in [Op::TopStorage, Op::SafeTotal, Op::LargestApps, Op::DevTools, Op::Plan, Op::Growth, Op::LargeFiles, Op::XcodeFiles] {
            let a = answer(op, &Facts::default());
            assert!(a.rows.is_empty() && matches!(a.actions[..], [Action::Need { .. }]), "{:?}", op);
        }
    }

    /// Every operation, with and without data, only reads. A mutating
    /// request ends in a button, and this module can't do more.
    #[test]
    fn no_operation_can_change_anything() {
        let r = report();
        for op in ALL {
            for sel in [0, 3] {
                let _ = answer(*op, &Facts { scan: Some(&r), selected: sel, ..Default::default() });
            }
        }
        let code: String = include_str!("assistant.rs").split("#[cfg(test)]").next().unwrap().lines().filter(|l| !l.trim_start().starts_with("//")).collect();
        for w in ["engine", "Authorizer", "move_to_trash", "maintenance::", "tools::", "std::fs", "Command", "std::process"] {
            assert!(!code.contains(w), "assistant.rs uses {}", w);
        }
    }

    #[test]
    fn a_missing_reading_is_not_called_normal() {
        let mut p = crate::performance::Sampler::default().sample();
        (p.warmed_up, p.cpu_total, p.memory_pressure, p.thermal) = (true, 5.0, Some("normal".into()), None);
        (p.swap_used, p.volumes) = (0, vec![]);
        let t = reasons(&p);
        assert!(t.contains("normal: processor, memory pressure.") && t.contains("did not report: temperature."), "{}", t);
    }

    #[test]
    fn slow_answer_names_only_reported_causes() {
        let p = crate::performance::Sample { warmed_up: true, cpu_total: 95.0, ..Default::default() };
        assert!(reasons(&p).contains("95% busy"));
        let calm = crate::performance::Sample { warmed_up: true, memory_pressure: Some("normal".into()), thermal: Some("nominal".into()), ..Default::default() };
        assert!(reasons(&calm).contains("no bottleneck"));
        assert!(!reasons(&Default::default()).contains("no bottleneck"));
    }
}

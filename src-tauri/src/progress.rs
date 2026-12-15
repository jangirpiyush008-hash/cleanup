// Phase 12 — MacBot progress (gamification), persisted in SQLite.
//
// Rules (HANDOVER §6.6):
//  - Never gates functionality. If the database can't be opened, every
//    feature still works; progress just isn't recorded.
//  - XP rewards careful behaviour (scanning, dry runs, reviewing, leaving
//    protected data alone), never bytes deleted. A 50 GB cleanup earns the
//    same as a 5 MB one.
//  - Levels 1–7.
//  - Events that prove real work (scan finished, dry run, confirmed Trash
//    move) are recorded by the backend commands themselves. The frontend
//    can only report a short allow-list of UI events, each capped per day.
//  - Nothing here stores file paths. Activity summaries are counts, sizes
//    and categories only.
//
// Tables: `xp_events`, `achievements`, `user_level` (+ `activity`, the
// scan/cleanup log shown on the Activity screen).

use chrono::{DateTime, Datelike, Utc};
use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;
use std::path::Path;
use std::sync::Mutex;

const SCHEMA_VERSION: i64 = 1;

/// XP event kinds. Backend-only kinds can't be sent from the webview.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    ScanCompleted,
    DeepScan,
    ProtectedFound,
    DryRun,
    CleanupConfirmed,
    CarefulCleanup,
    ReviewTrimmed,
    CoverageViewed,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::ScanCompleted => "scan_completed",
            Kind::DeepScan => "deep_scan",
            Kind::ProtectedFound => "protected_found",
            Kind::DryRun => "dry_run",
            Kind::CleanupConfirmed => "cleanup_confirmed",
            Kind::CarefulCleanup => "careful_cleanup",
            Kind::ReviewTrimmed => "review_trimmed",
            Kind::CoverageViewed => "coverage_viewed",
        }
    }
    /// (xp per event, events per UTC day that still earn XP)
    fn reward(self) -> (i64, i64) {
        match self {
            Kind::ScanCompleted => (10, 3),
            Kind::DeepScan => (5, 3),
            Kind::ProtectedFound => (5, 1),
            Kind::DryRun => (15, 3),
            Kind::CleanupConfirmed => (20, 3),
            Kind::CarefulCleanup => (10, 3),
            Kind::ReviewTrimmed => (5, 5),
            Kind::CoverageViewed => (5, 1),
        }
    }
    /// Kinds the frontend may report (UI-only actions). Everything else is
    /// recorded by the command that did the work.
    pub fn from_ui(s: &str) -> Option<Kind> {
        match s {
            "review_trimmed" => Some(Kind::ReviewTrimmed),
            "coverage_viewed" => Some(Kind::CoverageViewed),
            _ => None,
        }
    }
}

/// Cumulative XP needed to reach each level (index 0 = level 1).
pub const LEVELS: [(i64, &str); 7] = [
    (0, "Newcomer"),
    (60, "Explorer"),
    (180, "Tidy"),
    (400, "Careful"),
    (750, "Thorough"),
    (1250, "Guardian"),
    (2000, "Curator"),
];

pub fn level_for(xp: i64) -> u8 {
    LEVELS.iter().rposition(|(need, _)| xp >= *need).unwrap_or(0) as u8 + 1
}

struct AchievementDef {
    id: &'static str,
    title: &'static str,
    detail: &'static str,
}

const ACHIEVEMENTS: [AchievementDef; 10] = [
    AchievementDef { id: "first-look", title: "First look", detail: "Finish your first scan." },
    AchievementDef { id: "deep-diver", title: "Deep diver", detail: "Finish a Deep or Full system scan." },
    AchievementDef { id: "measure-twice", title: "Measure twice", detail: "Run a dry run before cleaning." },
    AchievementDef { id: "fresh-start", title: "Fresh start", detail: "Move your first items to the Trash." },
    AchievementDef { id: "guardian", title: "Guardian", detail: "Find protected data in a scan and leave it alone." },
    AchievementDef { id: "second-thoughts", title: "Second thoughts", detail: "Take an item back out of a cleanup during review." },
    AchievementDef { id: "fine-print", title: "Read the fine print", detail: "Check what a scan couldn't read." },
    AchievementDef { id: "careful-hands", title: "Careful hands", detail: "Clean up 5 times with a dry run first." },
    AchievementDef { id: "regular", title: "Regular check-up", detail: "Finish 10 scans." },
    AchievementDef { id: "habit", title: "Good habit", detail: "Scan in 4 different weeks." },
];

#[derive(Debug, Clone, Serialize)]
pub struct Achievement {
    pub id: String,
    pub title: String,
    pub detail: String,
    pub unlocked_at: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ProgressStatus {
    pub enabled: bool,
    pub level: u8,
    pub level_name: String,
    pub max_level: u8,
    pub xp_total: i64,
    /// XP earned inside the current level, and needed to finish it
    /// (0 at the top level).
    pub xp_into_level: i64,
    pub xp_for_level: i64,
    pub achievements: Vec<Achievement>,
    pub counts: Counts,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Counts {
    pub scans: i64,
    pub deep_scans: i64,
    pub dry_runs: i64,
    pub cleanups: i64,
    pub careful_cleanups: i64,
    pub reviews_trimmed: i64,
}

/// What a single award changed — the frontend uses it for MacBot's reaction.
#[derive(Debug, Clone, Default, Serialize)]
pub struct AwardResult {
    pub xp: i64,
    pub level_up: Option<u8>,
    pub unlocked: Vec<Achievement>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ActivityEntry {
    pub id: i64,
    pub kind: String,
    pub at: String,
    pub summary: serde_json::Value,
}

// ─── Store ───────────────────────────────────────────────────────

pub struct Store {
    conn: Connection,
}

impl Store {
    pub fn open(path: &Path) -> rusqlite::Result<Self> {
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let conn = Connection::open(path)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        Self::init(conn)
    }

    pub fn in_memory() -> rusqlite::Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(conn: Connection) -> rusqlite::Result<Self> {
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS xp_events (
                 id    INTEGER PRIMARY KEY,
                 kind  TEXT    NOT NULL,
                 xp    INTEGER NOT NULL,
                 day   TEXT    NOT NULL,
                 at    TEXT    NOT NULL
             );
             CREATE INDEX IF NOT EXISTS xp_events_kind_day ON xp_events(kind, day);
             CREATE TABLE IF NOT EXISTS achievements (
                 id          TEXT PRIMARY KEY,
                 unlocked_at TEXT NOT NULL
             );
             CREATE TABLE IF NOT EXISTS user_level (
                 id         INTEGER PRIMARY KEY CHECK (id = 1),
                 level      INTEGER NOT NULL,
                 xp_total   INTEGER NOT NULL,
                 updated_at TEXT    NOT NULL
             );
             CREATE TABLE IF NOT EXISTS activity (
                 id      INTEGER PRIMARY KEY,
                 kind    TEXT NOT NULL,
                 at      TEXT NOT NULL,
                 summary TEXT NOT NULL
             );",
        )?;
        conn.pragma_update(None, "user_version", SCHEMA_VERSION)?;
        Ok(Self { conn })
    }

    fn xp_total(&self) -> rusqlite::Result<i64> {
        self.conn
            .query_row("SELECT xp_total FROM user_level WHERE id = 1", [], |r| r.get(0))
            .optional()
            .map(|v| v.unwrap_or(0))
    }

    fn count(&self, kind: Kind) -> rusqlite::Result<i64> {
        self.conn.query_row(
            "SELECT COUNT(*) FROM xp_events WHERE kind = ?1",
            params![kind.as_str()],
            |r| r.get(0),
        )
    }

    pub fn counts(&self) -> rusqlite::Result<Counts> {
        Ok(Counts {
            scans: self.count(Kind::ScanCompleted)?,
            deep_scans: self.count(Kind::DeepScan)?,
            dry_runs: self.count(Kind::DryRun)?,
            cleanups: self.count(Kind::CleanupConfirmed)?,
            careful_cleanups: self.count(Kind::CarefulCleanup)?,
            reviews_trimmed: self.count(Kind::ReviewTrimmed)?,
        })
    }

    /// Distinct ISO weeks that contain a finished scan.
    fn scan_weeks(&self) -> rusqlite::Result<i64> {
        let mut stmt = self.conn.prepare("SELECT DISTINCT day FROM xp_events WHERE kind = 'scan_completed'")?;
        let days = stmt.query_map([], |r| r.get::<_, String>(0))?;
        let mut weeks = std::collections::HashSet::new();
        for d in days.flatten() {
            if let Ok(date) = chrono::NaiveDate::parse_from_str(&d, "%Y-%m-%d") {
                let w = date.iso_week();
                weeks.insert((w.year(), w.week()));
            }
        }
        Ok(weeks.len() as i64)
    }

    fn earned(&self, id: &str) -> rusqlite::Result<bool> {
        let c = self.counts()?;
        Ok(match id {
            "first-look" => c.scans >= 1,
            "deep-diver" => c.deep_scans >= 1,
            "measure-twice" => c.dry_runs >= 1,
            "fresh-start" => c.cleanups >= 1,
            "guardian" => self.count(Kind::ProtectedFound)? >= 1,
            "second-thoughts" => c.reviews_trimmed >= 1,
            "fine-print" => self.count(Kind::CoverageViewed)? >= 1,
            "careful-hands" => c.careful_cleanups >= 5,
            "regular" => c.scans >= 10,
            "habit" => self.scan_weeks()? >= 4,
            _ => false,
        })
    }

    fn unlocked_at(&self, id: &str) -> rusqlite::Result<Option<String>> {
        self.conn
            .query_row("SELECT unlocked_at FROM achievements WHERE id = ?1", params![id], |r| r.get(0))
            .optional()
    }

    /// Record one event. XP is granted only while the kind's daily cap
    /// isn't reached; the event is always counted (achievements use counts).
    pub fn award(&mut self, kind: Kind, now: DateTime<Utc>) -> rusqlite::Result<AwardResult> {
        let day = now.format("%Y-%m-%d").to_string();
        let at = now.to_rfc3339();
        let (xp, cap) = kind.reward();
        let tx = self.conn.transaction()?;
        let today: i64 = tx.query_row(
            "SELECT COUNT(*) FROM xp_events WHERE kind = ?1 AND day = ?2 AND xp > 0",
            params![kind.as_str(), day],
            |r| r.get(0),
        )?;
        let granted = if today < cap { xp } else { 0 };
        tx.execute(
            "INSERT INTO xp_events (kind, xp, day, at) VALUES (?1, ?2, ?3, ?4)",
            params![kind.as_str(), granted, day, at],
        )?;
        let before: i64 = tx
            .query_row("SELECT xp_total FROM user_level WHERE id = 1", [], |r| r.get(0))
            .optional()?
            .unwrap_or(0);
        let total = before + granted;
        let level = level_for(total);
        tx.execute(
            "INSERT INTO user_level (id, level, xp_total, updated_at) VALUES (1, ?1, ?2, ?3)
             ON CONFLICT(id) DO UPDATE SET level = ?1, xp_total = ?2, updated_at = ?3",
            params![level, total, at],
        )?;
        tx.commit()?;

        let mut unlocked = Vec::new();
        for def in ACHIEVEMENTS.iter() {
            if self.unlocked_at(def.id)?.is_none() && self.earned(def.id)? {
                self.conn.execute(
                    "INSERT OR IGNORE INTO achievements (id, unlocked_at) VALUES (?1, ?2)",
                    params![def.id, at],
                )?;
                unlocked.push(Achievement {
                    id: def.id.into(),
                    title: def.title.into(),
                    detail: def.detail.into(),
                    unlocked_at: Some(at.clone()),
                });
            }
        }
        let level_before = level_for(before);
        Ok(AwardResult {
            xp: granted,
            level_up: (level > level_before).then_some(level),
            unlocked,
        })
    }

    pub fn status(&self) -> rusqlite::Result<ProgressStatus> {
        let xp = self.xp_total()?;
        let level = level_for(xp);
        let idx = level as usize - 1;
        let (floor, name) = LEVELS[idx];
        let next = LEVELS.get(idx + 1).map(|(n, _)| *n);
        let mut achievements = Vec::new();
        for def in ACHIEVEMENTS.iter() {
            achievements.push(Achievement {
                id: def.id.into(),
                title: def.title.into(),
                detail: def.detail.into(),
                unlocked_at: self.unlocked_at(def.id)?,
            });
        }
        Ok(ProgressStatus {
            enabled: true,
            level,
            level_name: name.into(),
            max_level: LEVELS.len() as u8,
            xp_total: xp,
            xp_into_level: xp - floor,
            xp_for_level: next.map(|n| n - floor).unwrap_or(0),
            achievements,
            counts: self.counts()?,
        })
    }

    /// Clears XP, level and achievements. The activity log is separate.
    pub fn reset(&mut self) -> rusqlite::Result<()> {
        self.conn.execute_batch("DELETE FROM xp_events; DELETE FROM achievements; DELETE FROM user_level;")
    }

    // ── Activity log ──

    pub fn log_activity(&self, kind: &str, summary: &serde_json::Value, now: DateTime<Utc>) -> rusqlite::Result<()> {
        self.conn.execute(
            "INSERT INTO activity (kind, at, summary) VALUES (?1, ?2, ?3)",
            params![kind, now.to_rfc3339(), summary.to_string()],
        )?;
        // Keep the log bounded.
        self.conn.execute(
            "DELETE FROM activity WHERE id NOT IN (SELECT id FROM activity ORDER BY id DESC LIMIT 500)",
            [],
        )?;
        Ok(())
    }

    pub fn activity(&self, limit: i64) -> rusqlite::Result<Vec<ActivityEntry>> {
        let mut stmt = self.conn.prepare("SELECT id, kind, at, summary FROM activity ORDER BY id DESC LIMIT ?1")?;
        let rows = stmt.query_map(params![limit], |r| {
            let raw: String = r.get(3)?;
            Ok(ActivityEntry {
                id: r.get(0)?,
                kind: r.get(1)?,
                at: r.get(2)?,
                summary: serde_json::from_str(&raw).unwrap_or(serde_json::Value::Null),
            })
        })?;
        rows.collect()
    }

    pub fn clear_activity(&self) -> rusqlite::Result<()> {
        self.conn.execute("DELETE FROM activity", []).map(|_| ())
    }
}

// ─── Tauri state ─────────────────────────────────────────────────

/// Managed state. `store` is `None` when the database couldn't be opened —
/// the app keeps working without progress.
pub struct ProgressState {
    pub store: Mutex<Option<Store>>,
    /// Session id of the last scan that had a dry run, so a cleanup of the
    /// same scan earns "careful cleanup".
    pub dry_run_session: Mutex<Option<String>>,
}

impl ProgressState {
    pub fn open(path: &Path) -> Self {
        let store = match Store::open(path) {
            Ok(s) => Some(s),
            Err(e) => {
                eprintln!("progress store unavailable ({}): progress won't be saved", e);
                None
            }
        };
        Self { store: Mutex::new(store), dry_run_session: Mutex::new(None) }
    }

    pub fn disabled() -> Self {
        Self { store: Mutex::new(None), dry_run_session: Mutex::new(None) }
    }

    /// Award several kinds; merges the results. Never fails the caller.
    pub fn award_all(&self, kinds: &[Kind]) -> AwardResult {
        let mut out = AwardResult::default();
        let Ok(mut guard) = self.store.lock() else { return out };
        let Some(store) = guard.as_mut() else { return out };
        let now = Utc::now();
        for k in kinds {
            if let Ok(r) = store.award(*k, now) {
                out.xp += r.xp;
                if r.level_up.is_some() { out.level_up = r.level_up; }
                out.unlocked.extend(r.unlocked);
            }
        }
        out
    }

    pub fn log(&self, kind: &str, summary: serde_json::Value) {
        if let Ok(guard) = self.store.lock() {
            if let Some(store) = guard.as_ref() {
                let _ = store.log_activity(kind, &summary, Utc::now());
            }
        }
    }
}

// ─── Summaries (no paths) ────────────────────────────────────────

pub fn scan_summary(report: &crate::models::ScanReport) -> serde_json::Value {
    use crate::models::RiskLevel;
    let mut by_category = serde_json::Map::new();
    let (mut safe, mut review, mut protected) = (0u64, 0u64, 0u64);
    for i in &report.items {
        let key = serde_json::to_value(i.category).ok().and_then(|v| v.as_str().map(String::from)).unwrap_or_default();
        let cur = by_category.get(&key).and_then(|v| v.as_u64()).unwrap_or(0);
        by_category.insert(key, serde_json::json!(cur + i.size));
        match i.risk {
            RiskLevel::SafeToClean => safe += i.size,
            RiskLevel::Review => review += i.size,
            RiskLevel::Protected => protected += i.size,
        }
    }
    let c = &report.coverage;
    serde_json::json!({
        "mode": report.mode,
        "items": report.items.len(),
        "safe": safe,
        "review": review,
        "protected": protected,
        "byCategory": by_category,
        "errors": report.errors.len(),
        "cancelled": c.scanners_cancelled,
        "coverage": {
            "inspected": c.paths_inspected,
            "discovered": c.paths_discovered,
            "skippedPermission": c.paths_skipped_permission,
            "skippedOther": c.paths_skipped_other,
            "elapsedMs": c.elapsed_ms,
            "scanners": c.scanners_run.len(),
        },
    })
}

pub fn cleanup_summary(summary: &crate::models::CleanupSummary) -> serde_json::Value {
    use crate::models::DeletionOutcome;
    let (mut moved, mut skipped, mut failed) = (0, 0, 0);
    for r in &summary.results {
        match r.outcome {
            DeletionOutcome::MovedToTrash => moved += 1,
            DeletionOutcome::Skipped { .. } => skipped += 1,
            DeletionOutcome::Failed { .. } => failed += 1,
        }
    }
    serde_json::json!({ "moved": moved, "skipped": skipped, "failed": failed, "reclaimed": summary.total_reclaimed })
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn t(day: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, day, 12, 0, 0).unwrap()
    }

    #[test]
    fn levels_are_one_to_seven() {
        assert_eq!(level_for(0), 1);
        assert_eq!(level_for(59), 1);
        assert_eq!(level_for(60), 2);
        assert_eq!(level_for(1999), 6);
        assert_eq!(level_for(2000), 7);
        assert_eq!(level_for(1_000_000), 7);
    }

    #[test]
    fn award_grants_xp_and_unlocks_once() {
        let mut s = Store::in_memory().unwrap();
        let r = s.award(Kind::ScanCompleted, t(1)).unwrap();
        assert_eq!(r.xp, 10);
        assert_eq!(r.unlocked.iter().map(|a| a.id.as_str()).collect::<Vec<_>>(), vec!["first-look"]);
        let r2 = s.award(Kind::ScanCompleted, t(1)).unwrap();
        assert!(r2.unlocked.is_empty(), "first-look must not unlock twice");
        let st = s.status().unwrap();
        assert_eq!(st.xp_total, 20);
        assert_eq!(st.counts.scans, 2);
        assert!(st.achievements.iter().find(|a| a.id == "first-look").unwrap().unlocked_at.is_some());
    }

    #[test]
    fn daily_cap_stops_xp_but_still_counts() {
        let mut s = Store::in_memory().unwrap();
        for _ in 0..5 { s.award(Kind::ScanCompleted, t(2)).unwrap(); }
        let st = s.status().unwrap();
        assert_eq!(st.xp_total, 30, "3 scans per day earn XP");
        assert_eq!(st.counts.scans, 5, "every finished scan is counted");
        s.award(Kind::ScanCompleted, t(3)).unwrap();
        assert_eq!(s.status().unwrap().xp_total, 40, "cap resets the next day");
    }

    #[test]
    fn xp_does_not_depend_on_bytes() {
        // The only cleanup reward is a flat amount per confirmed cleanup.
        let mut s = Store::in_memory().unwrap();
        let r = s.award(Kind::CleanupConfirmed, t(4)).unwrap();
        assert_eq!(r.xp, Kind::CleanupConfirmed.reward().0);
    }

    #[test]
    fn level_up_is_reported() {
        let mut s = Store::in_memory().unwrap();
        let mut ups = vec![];
        for d in 1..=6 {
            for k in [Kind::ScanCompleted, Kind::DryRun, Kind::CleanupConfirmed] {
                if let Some(l) = s.award(k, t(d)).unwrap().level_up { ups.push(l); }
            }
        }
        // 6 days × 45 XP = 270 → level 3 (Tidy)
        assert_eq!(s.status().unwrap().level, 3);
        assert_eq!(ups, vec![2, 3]);
    }

    #[test]
    fn habit_needs_four_distinct_weeks() {
        let mut s = Store::in_memory().unwrap();
        for d in [1, 2, 3] { s.award(Kind::ScanCompleted, t(d)).unwrap(); } // same ISO week
        assert!(s.status().unwrap().achievements.iter().find(|a| a.id == "habit").unwrap().unlocked_at.is_none());
        for d in [8, 15] { s.award(Kind::ScanCompleted, t(d)).unwrap(); }
        assert!(s.status().unwrap().achievements.iter().find(|a| a.id == "habit").unwrap().unlocked_at.is_none());
        let r = s.award(Kind::ScanCompleted, t(22)).unwrap();
        assert!(r.unlocked.iter().any(|a| a.id == "habit"));
    }

    #[test]
    fn ui_can_only_report_allowlisted_kinds() {
        assert_eq!(Kind::from_ui("review_trimmed"), Some(Kind::ReviewTrimmed));
        assert_eq!(Kind::from_ui("coverage_viewed"), Some(Kind::CoverageViewed));
        for k in ["scan_completed", "dry_run", "cleanup_confirmed", "careful_cleanup", "deep_scan", "x"] {
            assert_eq!(Kind::from_ui(k), None, "{} must be backend-only", k);
        }
    }

    #[test]
    fn reset_clears_progress_but_not_activity() {
        let mut s = Store::in_memory().unwrap();
        s.award(Kind::ScanCompleted, t(1)).unwrap();
        s.log_activity("scan", &serde_json::json!({"items": 1}), t(1)).unwrap();
        s.reset().unwrap();
        let st = s.status().unwrap();
        assert_eq!((st.xp_total, st.level, st.counts.scans), (0, 1, 0));
        assert!(st.achievements.iter().all(|a| a.unlocked_at.is_none()));
        assert_eq!(s.activity(10).unwrap().len(), 1);
        s.clear_activity().unwrap();
        assert!(s.activity(10).unwrap().is_empty());
    }

    #[test]
    fn store_persists_across_reopen() {
        let dir = std::env::temp_dir().join(format!("mc-progress-{}", uuid::Uuid::new_v4()));
        let path = dir.join("progress.sqlite");
        {
            let mut s = Store::open(&path).unwrap();
            s.award(Kind::DryRun, t(5)).unwrap();
        }
        let s = Store::open(&path).unwrap();
        assert_eq!(s.status().unwrap().xp_total, 15);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn disabled_state_never_fails() {
        let st = ProgressState::disabled();
        let r = st.award_all(&[Kind::ScanCompleted]);
        assert_eq!(r.xp, 0);
        st.log("scan", serde_json::json!({}));
    }
}

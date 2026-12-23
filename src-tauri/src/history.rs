// v4: operations.sqlite, MacBot's record of what it did and what it saw.
//
//   op_sessions / op_items   every cleanup, uninstall, duplicate removal and
//                            maintenance task, item by item, written BEFORE
//                            the move and completed after it
//   snapshots*               folder and category sizes per storage scan, for
//                            growth over time
//   settings                 protection rules, app folders, project folders,
//                            automation
//   notices                  results of scheduled read-only checks
//
// Local only: nothing here is ever sent anywhere. Unlike the activity log
// (progress.sqlite), this file does hold paths, because recovery needs them;
// the History screen can clear it.
//
// If this store can't be opened, MacBot refuses to clean: an unrecorded
// deletion can't be explained or undone.

use crate::models::{DeletionOutcome, ScanItem};
use chrono::{DateTime, Utc};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

const SCHEMA_VERSION: i64 = 1;
const KEEP_SNAPSHOTS: i64 = 60;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct OpSession {
    pub id: String,
    /// cleanup | uninstall | duplicates | maintenance
    pub kind: String,
    pub title: String,
    pub started_at: String,
    /// None: MacBot was closed before the operation finished.
    pub finished_at: Option<String>,
    pub selected: i64,
    pub moved: i64,
    pub skipped: i64,
    pub failed: i64,
    /// Measured right before each confirmed move.
    pub bytes: i64,
    pub free_before: i64,
    pub free_after: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct OpItem {
    pub id: i64,
    pub session_id: String,
    pub path: String,
    pub name: String,
    pub category: String,
    pub scanner: String,
    pub app: Option<String>,
    pub risk: String,
    pub bytes: i64,
    /// pending | moved | skipped | failed | restored | interrupted
    pub status: String,
    pub reason: Option<String>,
    pub trash_path: Option<String>,
    pub at: String,
    /// Checked when read: is the item still in the Trash, and is it the
    /// same object? Never assumed.
    #[serde(default)]
    pub recovery: Recovery,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "kebab-case")]
pub enum Recovery {
    /// In the Trash (verified just now) and the original place is free.
    Restorable,
    /// In the Trash, but something else now sits at the original path or
    /// its folder is gone.
    InTrashBlocked,
    /// Not found in the Trash: emptied, or moved by someone.
    Gone,
    /// The platform didn't say where it went; look in the Trash by name.
    Unverified,
    #[default]
    NotApplicable,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct HistoryTotals {
    pub sessions: i64,
    pub items_moved: i64,
    pub bytes_moved: i64,
    /// Oldest → newest, one entry per month ("2026-05").
    pub by_month: Vec<(String, i64)>,
    pub by_category: Vec<(String, i64)>,
    /// Paths cleaned more than once: they refill.
    pub repeated: Vec<RepeatedPath>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RepeatedPath {
    pub path: String,
    pub name: String,
    pub times: i64,
    pub total_bytes: i64,
    pub last_bytes: i64,
    pub last_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SnapshotInput {
    pub scope: String,
    pub complete: bool,
    pub measured: i64,
    pub used: i64,
    pub capacity: i64,
    /// (path, allocated bytes, fully readable)
    pub dirs: Vec<(String, i64, bool)>,
    pub categories: Vec<(String, i64)>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SnapshotPoint {
    pub id: i64,
    pub at: String,
    pub scope: String,
    pub complete: bool,
    pub measured: i64,
    pub used: i64,
    pub capacity: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Growth {
    pub path: String,
    pub before: i64,
    pub after: i64,
    pub delta: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct GrowthReport {
    pub points: Vec<SnapshotPoint>,
    pub from: Option<String>,
    pub to: Option<String>,
    /// Folders measured completely in both snapshots, largest growth first.
    pub folders: Vec<Growth>,
    pub categories: Vec<Growth>,
    /// Folders left out because one of the two measurements was partial.
    pub not_comparable: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Notice {
    pub id: i64,
    pub task: String,
    pub at: String,
    pub title: String,
    pub detail: String,
    pub severity: String,
    pub seen: bool,
}

pub struct History {
    conn: Connection,
}

type R<T> = rusqlite::Result<T>;

fn ts(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

impl History {
    pub fn open(path: &Path) -> R<Self> {
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        Self::init(Connection::open(path)?)
    }

    pub fn in_memory() -> R<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(conn: Connection) -> R<Self> {
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        let v: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if v > SCHEMA_VERSION {
            // Written by a newer MacBot. Don't guess at its layout.
            return Err(rusqlite::Error::InvalidQuery);
        }
        conn.execute_batch(
            "PRAGMA journal_mode = WAL; PRAGMA foreign_keys = ON;
             CREATE TABLE IF NOT EXISTS op_sessions (
               id TEXT PRIMARY KEY, kind TEXT NOT NULL, title TEXT NOT NULL,
               started_at TEXT NOT NULL, finished_at TEXT,
               selected INTEGER NOT NULL, moved INTEGER NOT NULL DEFAULT 0,
               skipped INTEGER NOT NULL DEFAULT 0, failed INTEGER NOT NULL DEFAULT 0,
               bytes INTEGER NOT NULL DEFAULT 0, free_before INTEGER NOT NULL, free_after INTEGER);
             CREATE TABLE IF NOT EXISTS op_items (
               id INTEGER PRIMARY KEY, session_id TEXT NOT NULL REFERENCES op_sessions(id) ON DELETE CASCADE,
               path TEXT NOT NULL, name TEXT NOT NULL, category TEXT NOT NULL, scanner TEXT NOT NULL,
               app TEXT, risk TEXT NOT NULL, bytes INTEGER NOT NULL DEFAULT 0, status TEXT NOT NULL,
               reason TEXT, trash_path TEXT, dev TEXT, ino TEXT, at TEXT NOT NULL);
             CREATE INDEX IF NOT EXISTS op_items_session ON op_items(session_id);
             CREATE INDEX IF NOT EXISTS op_items_path ON op_items(path, status);
             CREATE TABLE IF NOT EXISTS snapshots (
               id INTEGER PRIMARY KEY, at TEXT NOT NULL, scope TEXT NOT NULL, complete INTEGER NOT NULL,
               measured INTEGER NOT NULL, used INTEGER NOT NULL, capacity INTEGER NOT NULL);
             CREATE TABLE IF NOT EXISTS snapshot_dirs (
               snapshot_id INTEGER NOT NULL REFERENCES snapshots(id) ON DELETE CASCADE,
               path TEXT NOT NULL, bytes INTEGER NOT NULL, complete INTEGER NOT NULL,
               PRIMARY KEY (snapshot_id, path)) WITHOUT ROWID;
             CREATE TABLE IF NOT EXISTS snapshot_categories (
               snapshot_id INTEGER NOT NULL REFERENCES snapshots(id) ON DELETE CASCADE,
               category TEXT NOT NULL, bytes INTEGER NOT NULL,
               PRIMARY KEY (snapshot_id, category)) WITHOUT ROWID;
             CREATE TABLE IF NOT EXISTS settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS notices (
               id INTEGER PRIMARY KEY, task TEXT NOT NULL, at TEXT NOT NULL, title TEXT NOT NULL,
               detail TEXT NOT NULL, severity TEXT NOT NULL, seen INTEGER NOT NULL DEFAULT 0);",
        )?;
        conn.pragma_update(None, "user_version", SCHEMA_VERSION)?;
        Ok(Self { conn })
    }

    // ─── Operations ───────────────────────────────────────────────

    pub fn begin(&self, id: &str, kind: &str, title: &str, selected: usize, free_before: u64) -> R<()> {
        self.conn.execute(
            "INSERT INTO op_sessions (id, kind, title, started_at, selected, free_before) VALUES (?1,?2,?3,?4,?5,?6)",
            params![id, kind, title, ts(Utc::now()), selected as i64, free_before as i64],
        )?;
        Ok(())
    }

    /// Written before the move, so a crash leaves a trace.
    pub fn item_pending(&self, session: &str, item: &ScanItem, bytes: u64, identity: Option<(u64, u64)>) -> R<i64> {
        self.insert_item(session, item, bytes, "pending", None, identity)
    }

    pub fn item_skipped(&self, session: &str, item: &ScanItem, reason: &str) -> R<i64> {
        self.insert_item(session, item, 0, "skipped", Some(reason), None)
    }

    fn insert_item(&self, session: &str, i: &ScanItem, bytes: u64, status: &str, reason: Option<&str>, id: Option<(u64, u64)>) -> R<i64> {
        self.conn.execute(
            "INSERT INTO op_items (session_id, path, name, category, scanner, app, risk, bytes, status, reason, dev, ino, at)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)",
            params![
                session, i.path, i.display_name, i.category.label(), i.scanner, i.app, i.risk.label(), bytes as i64, status, reason,
                id.map(|x| x.0.to_string()), id.map(|x| x.1.to_string()), ts(Utc::now())
            ],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn item_done(&self, item_id: i64, outcome: &DeletionOutcome, bytes: u64, trash: Option<&Path>) -> R<()> {
        let (status, reason) = match outcome {
            DeletionOutcome::MovedToTrash => ("moved", None),
            DeletionOutcome::Skipped { reason } => ("skipped", Some(reason.as_str())),
            DeletionOutcome::Failed { reason } => ("failed", Some(reason.as_str())),
        };
        let bytes = if status == "moved" { bytes as i64 } else { 0 };
        self.conn.execute(
            "UPDATE op_items SET status=?2, reason=?3, bytes=?4, trash_path=?5, at=?6 WHERE id=?1",
            params![item_id, status, reason, bytes, trash.map(|p| p.to_string_lossy().into_owned()), ts(Utc::now())],
        )?;
        Ok(())
    }

    pub fn finish(&self, id: &str, free_after: u64) -> R<()> {
        self.conn.execute(
            "UPDATE op_sessions SET finished_at=?2, free_after=?3,
               moved   =(SELECT COUNT(*) FROM op_items WHERE session_id=?1 AND status='moved'),
               skipped =(SELECT COUNT(*) FROM op_items WHERE session_id=?1 AND status='skipped'),
               failed  =(SELECT COUNT(*) FROM op_items WHERE session_id=?1 AND status='failed'),
               bytes   =(SELECT COALESCE(SUM(bytes),0) FROM op_items WHERE session_id=?1 AND status='moved')
             WHERE id=?1",
            params![id, ts(Utc::now()), free_after as i64],
        )?;
        Ok(())
    }

    /// One-line record for a maintenance task.
    pub fn record_task(&self, title: &str, ok: bool, detail: &str) -> R<()> {
        let id = uuid::Uuid::new_v4().to_string();
        let now = ts(Utc::now());
        self.conn.execute(
            "INSERT INTO op_sessions (id, kind, title, started_at, finished_at, selected, moved, failed, free_before)
             VALUES (?1,'maintenance',?2,?3,?3,1,0,?4,0)",
            params![id, format!("{}: {}", title, detail), now, if ok { 0 } else { 1 }],
        )?;
        Ok(())
    }

    /// Called at start-up: items that were about to move when MacBot was
    /// closed are marked as such, never guessed to be done.
    pub fn close_interrupted(&self) -> R<usize> {
        let n = self.conn.execute(
            "UPDATE op_items SET status='interrupted', reason='MacBot was closed during this step. Check the original place and the Trash.' WHERE status='pending'",
            [],
        )?;
        Ok(n)
    }

    pub fn sessions(&self, limit: i64) -> R<Vec<OpSession>> {
        let mut q = self.conn.prepare(
            "SELECT id, kind, title, started_at, finished_at, selected, moved, skipped, failed, bytes, free_before, free_after
             FROM op_sessions ORDER BY started_at DESC, rowid DESC LIMIT ?1",
        )?;
        let rows = q.query_map([limit], |r| {
            Ok(OpSession {
                id: r.get(0)?, kind: r.get(1)?, title: r.get(2)?, started_at: r.get(3)?, finished_at: r.get(4)?,
                selected: r.get(5)?, moved: r.get(6)?, skipped: r.get(7)?, failed: r.get(8)?, bytes: r.get(9)?,
                free_before: r.get(10)?, free_after: r.get(11)?,
            })
        })?;
        rows.collect()
    }

    pub fn items(&self, session: &str) -> R<Vec<OpItem>> {
        let mut q = self.conn.prepare(
            "SELECT id, session_id, path, name, category, scanner, app, risk, bytes, status, reason, trash_path, at, dev, ino
             FROM op_items WHERE session_id=?1 ORDER BY id",
        )?;
        let rows = q.query_map([session], Self::row_to_item)?;
        rows.collect()
    }

    fn row_to_item(r: &rusqlite::Row) -> R<OpItem> {
        let mut it = OpItem {
            id: r.get(0)?, session_id: r.get(1)?, path: r.get(2)?, name: r.get(3)?, category: r.get(4)?, scanner: r.get(5)?,
            app: r.get(6)?, risk: r.get(7)?, bytes: r.get(8)?, status: r.get(9)?, reason: r.get(10)?, trash_path: r.get(11)?,
            at: r.get(12)?, recovery: Recovery::NotApplicable,
        };
        let id: Option<(u64, u64)> = match (r.get::<_, Option<String>>(13)?, r.get::<_, Option<String>>(14)?) {
            (Some(d), Some(i)) => d.parse().ok().zip(i.parse().ok()),
            _ => None,
        };
        if it.status == "moved" {
            it.recovery = recovery_state(&it, id);
        }
        Ok(it)
    }

    /// Put one item back where it came from. Verifies, right now, that the
    /// object in the Trash is the one that was moved.
    pub fn restore(&self, item_id: i64) -> Result<OpItem, String> {
        let item = self
            .conn
            .query_row(
                "SELECT id, session_id, path, name, category, scanner, app, risk, bytes, status, reason, trash_path, at, dev, ino FROM op_items WHERE id=?1",
                [item_id],
                Self::row_to_item,
            )
            .optional()
            .map_err(|e| e.to_string())?
            .ok_or("That item is not in the history.")?;
        match item.recovery {
            Recovery::Restorable => {}
            Recovery::InTrashBlocked => return Err("The original place is taken or its folder is gone. Drag it out of the Trash instead.".into()),
            Recovery::Gone => return Err("It is no longer in the Trash.".into()),
            Recovery::Unverified => return Err("Its place in the Trash isn't known. Open the Trash and look for it by name.".into()),
            Recovery::NotApplicable => return Err("This item was not moved to the Trash.".into()),
        }
        let from = PathBuf::from(item.trash_path.clone().unwrap_or_default());
        crate::platform::trash::put_back(&from, Path::new(&item.path))?;
        self.conn
            .execute("UPDATE op_items SET status='restored', reason='Put back from the Trash.' WHERE id=?1", [item_id])
            .map_err(|e| format!("It was put back, but the history could not be updated: {}", e))?;
        Ok(OpItem { status: "restored".into(), recovery: Recovery::NotApplicable, ..item })
    }

    pub fn totals(&self) -> R<HistoryTotals> {
        let pairs = |sql: &str| -> R<Vec<(String, i64)>> {
            let mut q = self.conn.prepare(sql)?;
            let v = q.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect();
            v
        };
        let (items_moved, bytes_moved) =
            self.conn.query_row("SELECT COUNT(*), COALESCE(SUM(bytes),0) FROM op_items WHERE status='moved'", [], |r| Ok((r.get(0)?, r.get(1)?)))?;
        let mut q = self.conn.prepare(
            "SELECT path, name, COUNT(*), SUM(bytes),
                    (SELECT bytes FROM op_items b WHERE b.path=a.path AND b.status='moved' ORDER BY id DESC LIMIT 1), MAX(at)
             FROM op_items a WHERE status='moved' GROUP BY path HAVING COUNT(*) > 1 ORDER BY 4 DESC LIMIT 20",
        )?;
        let repeated = q
            .query_map([], |r| {
                Ok(RepeatedPath { path: r.get(0)?, name: r.get(1)?, times: r.get(2)?, total_bytes: r.get(3)?, last_bytes: r.get(4)?, last_at: r.get(5)? })
            })?
            .collect::<R<Vec<_>>>()?;
        Ok(HistoryTotals {
            sessions: self.conn.query_row("SELECT COUNT(*) FROM op_sessions WHERE moved > 0", [], |r| r.get(0))?,
            items_moved,
            bytes_moved,
            by_month: pairs("SELECT substr(at,1,7), SUM(bytes) FROM op_items WHERE status='moved' GROUP BY 1 ORDER BY 1")?,
            by_category: pairs("SELECT category, SUM(bytes) FROM op_items WHERE status='moved' GROUP BY 1 ORDER BY 2 DESC")?,
            repeated,
        })
    }

    pub fn clear_operations(&self) -> R<()> {
        self.conn.execute_batch("DELETE FROM op_items; DELETE FROM op_sessions;")
    }

    /// Check MacBot's own file and give back unused space.
    pub fn compact(&self) -> Result<String, String> {
        let ok: String = self.conn.query_row("PRAGMA quick_check(1)", [], |r| r.get(0)).map_err(|e| e.to_string())?;
        if ok != "ok" {
            return Err(format!("The history file is damaged: {}", ok));
        }
        self.conn.execute_batch("VACUUM;").map_err(|e| e.to_string())?;
        Ok("Checked and compacted.".into())
    }

    // ─── Snapshots (growth over time) ─────────────────────────────

    pub fn add_snapshot(&mut self, s: &SnapshotInput, at: DateTime<Utc>) -> R<i64> {
        let tx = self.conn.transaction()?;
        tx.execute(
            "INSERT INTO snapshots (at, scope, complete, measured, used, capacity) VALUES (?1,?2,?3,?4,?5,?6)",
            params![ts(at), s.scope, s.complete, s.measured, s.used, s.capacity],
        )?;
        let id = tx.last_insert_rowid();
        {
            let mut d = tx.prepare("INSERT OR REPLACE INTO snapshot_dirs VALUES (?1,?2,?3,?4)")?;
            for (p, b, c) in &s.dirs {
                d.execute(params![id, p, b, c])?;
            }
            let mut c = tx.prepare("INSERT OR REPLACE INTO snapshot_categories VALUES (?1,?2,?3)")?;
            for (k, b) in &s.categories {
                c.execute(params![id, k, b])?;
            }
        }
        tx.execute("DELETE FROM snapshots WHERE id NOT IN (SELECT id FROM snapshots ORDER BY id DESC LIMIT ?1)", [KEEP_SNAPSHOTS])?;
        tx.commit()?;
        Ok(id)
    }

    /// Compare the newest snapshot with the newest one that is at least
    /// `min_days` older and covered the same scope.
    pub fn growth(&self, min_days: i64) -> R<GrowthReport> {
        let mut q = self.conn.prepare("SELECT id, at, scope, complete, measured, used, capacity FROM snapshots ORDER BY id DESC")?;
        let all: Vec<SnapshotPoint> = q
            .query_map([], |r| {
                Ok(SnapshotPoint { id: r.get(0)?, at: r.get(1)?, scope: r.get(2)?, complete: r.get(3)?, measured: r.get(4)?, used: r.get(5)?, capacity: r.get(6)? })
            })?
            .collect::<R<_>>()?;
        let mut rep = GrowthReport { points: all.iter().rev().cloned().collect(), ..Default::default() };
        let Some(new) = all.first() else { return Ok(rep) };
        let when = |s: &str| DateTime::parse_from_rfc3339(s).ok();
        let old = all.iter().skip(1).find(|o| {
            o.scope == new.scope
                && matches!((when(&new.at), when(&o.at)), (Some(a), Some(b)) if (a - b).num_seconds() >= min_days * 86_400)
        });
        let Some(old) = old else { return Ok(rep) };
        rep.from = Some(old.at.clone());
        rep.to = Some(new.at.clone());
        let mut d = self.conn.prepare(
            "SELECT n.path, o.bytes, n.bytes, o.complete AND n.complete FROM snapshot_dirs n
             JOIN snapshot_dirs o ON o.path = n.path AND o.snapshot_id = ?2 WHERE n.snapshot_id = ?1",
        )?;
        for row in d.query_map(params![new.id, old.id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, i64>(2)?, r.get::<_, bool>(3)?)))? {
            let (path, before, after, ok) = row?;
            if !ok {
                rep.not_comparable += 1;
            } else if before != after {
                rep.folders.push(Growth { path, before, after, delta: after - before });
            }
        }
        rep.folders.sort_by_key(|g| std::cmp::Reverse(g.delta));
        let mut c = self.conn.prepare(
            "SELECT n.category, COALESCE(o.bytes,0), n.bytes FROM snapshot_categories n
             LEFT JOIN snapshot_categories o ON o.category = n.category AND o.snapshot_id = ?2 WHERE n.snapshot_id = ?1",
        )?;
        for row in c.query_map(params![new.id, old.id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, i64>(2)?)))? {
            let (path, before, after) = row?;
            rep.categories.push(Growth { path, before, after, delta: after - before });
        }
        rep.categories.sort_by_key(|g| std::cmp::Reverse(g.delta.abs()));
        Ok(rep)
    }

    pub fn clear_snapshots(&self) -> R<()> {
        self.conn.execute_batch("DELETE FROM snapshots;")
    }

    // ─── Settings ─────────────────────────────────────────────────

    /// `Err` on unreadable or corrupt data: callers that protect files must
    /// not carry on as if there were no rules.
    pub fn setting<T: DeserializeOwned + Default>(&self, key: &str) -> Result<T, String> {
        let v: Option<String> =
            self.conn.query_row("SELECT value FROM settings WHERE key=?1", [key], |r| r.get(0)).optional().map_err(|e| e.to_string())?;
        match v {
            None => Ok(T::default()),
            Some(s) => serde_json::from_str(&s).map_err(|e| format!("Saved setting \"{}\" can't be read: {}", key, e)),
        }
    }

    pub fn set_setting<T: Serialize>(&self, key: &str, value: &T) -> Result<(), String> {
        let s = serde_json::to_string(value).map_err(|e| e.to_string())?;
        self.conn
            .execute("INSERT INTO settings VALUES (?1,?2) ON CONFLICT(key) DO UPDATE SET value=?2", params![key, s])
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    // ─── Notices ──────────────────────────────────────────────────

    pub fn add_notice(&self, task: &str, title: &str, detail: &str, severity: &str) -> R<()> {
        self.conn.execute(
            "INSERT INTO notices (task, at, title, detail, severity) VALUES (?1,?2,?3,?4,?5)",
            params![task, ts(Utc::now()), title, detail, severity],
        )?;
        self.conn.execute("DELETE FROM notices WHERE id NOT IN (SELECT id FROM notices ORDER BY id DESC LIMIT 200)", [])?;
        Ok(())
    }

    pub fn notices(&self, limit: i64) -> R<Vec<Notice>> {
        let mut q = self.conn.prepare("SELECT id, task, at, title, detail, severity, seen FROM notices ORDER BY id DESC LIMIT ?1")?;
        let v = q
            .query_map([limit], |r| {
                Ok(Notice { id: r.get(0)?, task: r.get(1)?, at: r.get(2)?, title: r.get(3)?, detail: r.get(4)?, severity: r.get(5)?, seen: r.get(6)? })
            })?
            .collect();
        v
    }

    pub fn mark_notices_seen(&self) -> R<()> {
        self.conn.execute("UPDATE notices SET seen=1", []).map(|_| ())
    }
}

fn recovery_state(it: &OpItem, id: Option<(u64, u64)>) -> Recovery {
    let Some(t) = &it.trash_path else { return Recovery::Unverified };
    let t = Path::new(t);
    match std::fs::symlink_metadata(t) {
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => return Recovery::Unverified,
        Err(_) => return Recovery::Gone,
        Ok(_) => {}
    }
    if id.is_some() && crate::platform::trash::identity(t) != id {
        return Recovery::Gone; // another item now has that name
    }
    let orig = Path::new(&it.path);
    let free = std::fs::symlink_metadata(orig).is_err() && orig.parent().map_or(false, |p| p.is_dir());
    if free {
        Recovery::Restorable
    } else {
        Recovery::InTrashBlocked
    }
}

/// Tauri state. `None` = the store could not be opened.
pub struct HistoryState {
    pub store: Mutex<Option<History>>,
    pub error: Option<String>,
}

impl HistoryState {
    pub fn open(path: &Path) -> Self {
        match History::open(path) {
            Ok(h) => {
                let _ = h.close_interrupted();
                Self { store: Mutex::new(Some(h)), error: None }
            }
            Err(e) => Self { store: Mutex::new(None), error: Some(e.to_string()) },
        }
    }

    pub fn disabled(why: &str) -> Self {
        Self { store: Mutex::new(None), error: Some(why.into()) }
    }

    pub fn with<T>(&self, f: impl FnOnce(&mut History) -> Result<T, String>) -> Result<T, String> {
        let mut g = self.store.lock().unwrap_or_else(|p| p.into_inner());
        match g.as_mut() {
            Some(h) => f(h),
            None => Err(format!(
                "MacBot's history file can't be opened ({}). Until it can, nothing is cleaned, because the operation could not be recorded.",
                self.error.as_deref().unwrap_or("unknown reason")
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{Category, RiskLevel};

    fn item(p: &str) -> ScanItem {
        ScanItem::new(p.into(), 10, "thing", Category::Temp, RiskLevel::SafeToClean, "", "", None)
    }

    #[test]
    fn records_every_outcome_and_totals_only_what_moved() {
        let h = History::in_memory().unwrap();
        h.begin("s1", "cleanup", "Cleanup", 3, 100).unwrap();
        let a = h.item_pending("s1", &item("/tmp/a"), 500, None).unwrap();
        h.item_done(a, &DeletionOutcome::MovedToTrash, 500, None).unwrap();
        let b = h.item_pending("s1", &item("/tmp/b"), 900, None).unwrap();
        h.item_done(b, &DeletionOutcome::Failed { reason: "no".into() }, 900, None).unwrap();
        h.item_skipped("s1", &item("/tmp/c"), "in use").unwrap();
        h.finish("s1", 600).unwrap();
        let s = &h.sessions(10).unwrap()[0];
        assert_eq!((s.moved, s.failed, s.skipped, s.bytes), (1, 1, 1, 500));
        let t = h.totals().unwrap();
        assert_eq!((t.items_moved, t.bytes_moved), (1, 500));
        let it = h.items("s1").unwrap();
        assert_eq!(it[0].recovery, Recovery::Unverified, "never claimed restorable without a verified place");
        assert_eq!(it[2].reason.as_deref(), Some("in use"));
        assert!(h.restore(it[0].id).is_err());
    }

    #[test]
    fn interrupted_operations_are_reported_as_such() {
        let h = History::in_memory().unwrap();
        h.begin("s1", "cleanup", "Cleanup", 1, 0).unwrap();
        h.item_pending("s1", &item("/tmp/a"), 1, None).unwrap();
        assert_eq!(h.close_interrupted().unwrap(), 1);
        assert_eq!(h.items("s1").unwrap()[0].status, "interrupted");
        assert!(h.sessions(1).unwrap()[0].finished_at.is_none());
    }

    #[test]
    fn restore_checks_identity_and_place() {
        let d = std::env::temp_dir().join(format!("mc-hist-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(d.join("Trash")).unwrap();
        std::fs::create_dir_all(d.join("home")).unwrap();
        let (orig, trashed) = (d.join("home/x"), d.join("Trash/x"));
        std::fs::write(&trashed, b"data").unwrap();
        let id = crate::platform::trash::identity(&trashed);
        let h = History::in_memory().unwrap();
        h.begin("s", "cleanup", "", 1, 0).unwrap();
        let i = h.item_pending("s", &item(orig.to_str().unwrap()), 4, id).unwrap();
        h.item_done(i, &DeletionOutcome::MovedToTrash, 4, Some(&trashed)).unwrap();
        assert_eq!(h.items("s").unwrap()[0].recovery, Recovery::Restorable);
        std::fs::write(&orig, b"new file").unwrap();
        assert_eq!(h.items("s").unwrap()[0].recovery, Recovery::InTrashBlocked);
        std::fs::remove_file(&orig).unwrap();
        h.restore(i).unwrap();
        assert_eq!(std::fs::read(&orig).unwrap(), b"data");
        assert_eq!(h.items("s").unwrap()[0].status, "restored");
        // Someone else's item under the same name in the Trash is not ours.
        #[cfg(unix)]
        {
            let j = h.item_pending("s", &item(orig.to_str().unwrap()), 4, id).unwrap();
            h.item_done(j, &DeletionOutcome::MovedToTrash, 4, Some(&trashed)).unwrap();
            std::fs::write(&trashed, b"other").unwrap();
            assert_eq!(h.items("s").unwrap()[1].recovery, Recovery::Gone);
        }
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn growth_compares_only_complete_measurements() {
        let mut h = History::in_memory().unwrap();
        let t0 = Utc::now() - chrono::Duration::days(10);
        let snap = |a, b, ok| SnapshotInput {
            scope: "home".into(), complete: true, dirs: vec![("/h/a".into(), a, true), ("/h/b".into(), b, ok)],
            categories: vec![("caches".into(), a)], ..Default::default()
        };
        h.add_snapshot(&snap(100, 50, false), t0).unwrap();
        assert!(h.growth(1).unwrap().from.is_none(), "one snapshot is no trend");
        h.add_snapshot(&snap(300, 10, true), Utc::now()).unwrap();
        let g = h.growth(1).unwrap();
        assert_eq!((g.folders.len(), g.folders[0].delta, g.not_comparable), (1, 200, 1));
        assert_eq!(g.categories[0].delta, 200);
        assert!(h.growth(30).unwrap().from.is_none());
    }

    #[test]
    fn corrupt_settings_are_an_error_not_empty_rules() {
        let h = History::in_memory().unwrap();
        let r: crate::safety::rules::ProtectionRules = h.setting("rules").unwrap();
        assert_eq!(r, Default::default());
        h.conn.execute("INSERT INTO settings VALUES ('rules','{broken')", []).unwrap();
        assert!(h.setting::<crate::safety::rules::ProtectionRules>("rules").is_err());
    }

    #[test]
    fn repeated_cleanups_are_compared() {
        let h = History::in_memory().unwrap();
        for (s, b) in [("s1", 100u64), ("s2", 40)] {
            h.begin(s, "cleanup", "", 1, 0).unwrap();
            let i = h.item_pending(s, &item("/tmp/cache"), b, None).unwrap();
            h.item_done(i, &DeletionOutcome::MovedToTrash, b, None).unwrap();
            h.finish(s, 0).unwrap();
        }
        let r = h.totals().unwrap().repeated;
        assert_eq!((r.len(), r[0].times, r[0].total_bytes, r[0].last_bytes), (1, 2, 140, 40));
    }
}

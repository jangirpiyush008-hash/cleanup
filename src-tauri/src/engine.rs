// v4: runs an authorized operation from start to finish.
//
// For each item: authorize → record "about to move" → move to Trash →
// verify it really left and that what arrived is the same object → record
// the result. One bad item never stops the others; an item that can't be
// recorded is not touched.

use crate::history::HistoryState;
use crate::models::*;
use crate::safety::authorize::{Authorizer, CleanupScope};
use crate::safety::rules::ProtectionRules;
use std::path::{Path, PathBuf};

/// The move itself. A trait so tests can use a folder as the Trash.
pub trait Mover: Send + Sync {
    fn move_to_trash(&self, path: &Path) -> Result<Option<PathBuf>, String>;
}

pub struct SystemTrash;
impl Mover for SystemTrash {
    fn move_to_trash(&self, path: &Path) -> Result<Option<PathBuf>, String> {
        crate::platform::trash::move_to_trash(path)
    }
}

/// A list the user can select from, produced by one feature. Kept in memory
/// by the backend; the frontend only ever sends back ids.
#[derive(Debug, Clone, Default)]
pub struct CandidateSet {
    pub session_id: String,
    pub scope: CleanupScope,
    pub title: String,
    pub items: Vec<ScanItem>,
}

pub struct RunResult {
    pub operation_id: String,
    pub results: Vec<DeletionResult>,
    pub moved_bytes: u64,
}

pub fn run(
    items: Vec<ScanItem>,
    title: &str,
    auth: &Authorizer,
    history: &HistoryState,
    mover: &dyn Mover,
    on_item: &mut dyn FnMut(&DeletionResult),
) -> Result<RunResult, String> {
    check_selection(&items, auth.scope())?;
    auth.selecting(&items);
    let op = uuid::Uuid::new_v4().to_string();
    let free = crate::platform::home_volume_stats().free;
    history.with(|h| h.begin(&op, auth.scope().kind(), title, items.len(), free).map_err(|e| e.to_string()))?;
    let mut results = Vec::with_capacity(items.len());
    for item in items {
        let r = one(item, &op, auth, history, mover);
        on_item(&r);
        results.push(r);
    }
    let free = crate::platform::home_volume_stats().free;
    // The items carry the truth already; a failed summary must not hide them.
    let _ = history.with(|h| h.finish(&op, free).map_err(|e| e.to_string()));
    let moved_bytes = results.iter().map(|r| r.bytes_reclaimed).sum();
    Ok(RunResult { operation_id: op, results, moved_bytes })
}

fn one(item: ScanItem, op: &str, auth: &Authorizer, history: &HistoryState, mover: &dyn Mover) -> DeletionResult {
    let skip = |item: ScanItem, reason: String| DeletionResult { item, outcome: DeletionOutcome::Skipped { reason }, bytes_reclaimed: 0 };
    let ok = match auth.authorize(&item) {
        Ok(a) => a,
        Err(reason) => {
            let _ = history.with(|h| h.item_skipped(op, &item, &reason).map_err(|e| e.to_string()));
            return skip(item, reason);
        }
    };
    let bytes = ok.measured.allocated.unwrap_or(ok.measured.logical);
    let before = crate::platform::trash::identity(&ok.canonical);
    // The object measured must still be the one that was reviewed.
    let scanned = item.fingerprint.as_ref().and_then(|f| f.dev.zip(f.ino));
    if scanned.is_some() && scanned != before {
        let reason = "Item was replaced while it was being checked; skipped.".to_string();
        let _ = history.with(|h| h.item_skipped(op, &item, &reason).map_err(|e| e.to_string()));
        return skip(item, reason);
    }
    let rec = match history.with(|h| h.item_pending(op, &item, bytes, before).map_err(|e| e.to_string())) {
        Ok(id) => id,
        Err(e) => return skip(item, format!("Not touched, because it could not be recorded: {}", e)),
    };
    let (outcome, landed) = match mover.move_to_trash(&ok.canonical) {
        Err(e) => (DeletionOutcome::Failed { reason: e }, None),
        Ok(landed) => match &landed {
            // Something swapped the path in the instant before the move:
            // put the wrong object straight back.
            Some(t) if before.is_some() && crate::platform::trash::identity(t) != before => {
                let back = crate::platform::trash::put_back(t, &ok.canonical);
                let reason = match back {
                    Ok(()) => "The item changed at the last moment. What was moved has been put back.".to_string(),
                    Err(e) => format!("The item changed at the last moment and is now in the Trash ({}).", e),
                };
                (DeletionOutcome::Failed { reason }, landed)
            }
            _ if std::fs::symlink_metadata(&ok.canonical).is_ok() && crate::platform::trash::identity(&ok.canonical) == before => {
                (DeletionOutcome::Failed { reason: "The system reported success, but the item is still there.".into() }, None)
            }
            _ => (DeletionOutcome::MovedToTrash, landed),
        },
    };
    let moved = matches!(outcome, DeletionOutcome::MovedToTrash);
    let _ = history.with(|h| h.item_done(rec, &outcome, bytes, landed.as_deref()).map_err(|e| e.to_string()));
    DeletionResult { item, outcome, bytes_reclaimed: if moved { bytes } else { 0 } }
}

/// Checks on the selection as a whole, before anything is touched.
pub fn check_selection(items: &[ScanItem], scope: &CleanupScope) -> Result<(), String> {
    if items.is_empty() {
        return Err("Nothing is selected.".into());
    }
    if let CleanupScope::Duplicates { groups } = scope {
        let selected: std::collections::HashSet<&str> = items.iter().map(|i| i.path.as_str()).collect();
        for i in items {
            let group = groups.get(&i.path).ok_or("A selected file is not part of a duplicate group.")?;
            if group.iter().all(|p| selected.contains(p.as_str())) {
                return Err(format!("Every copy of \"{}\" is selected. Keep at least one.", i.display_name));
            }
        }
    }
    if let CleanupScope::SimilarPhotos { peers } = scope {
        let selected: std::collections::HashSet<&str> = items.iter().map(|i| i.path.as_str()).collect();
        for i in items {
            let like = peers.get(&i.path).ok_or("A selected photo is not part of a similar group.")?;
            if like.iter().all(|p| selected.contains(p.path.as_str())) {
                return Err(format!("No photo that looks like \"{}\" would be left. Keep at least one.", i.display_name));
            }
        }
    }
    Ok(())
}

/// Dry run through the same pipeline. Moves nothing, records nothing.
pub fn preview(items: Vec<ScanItem>, auth: &Authorizer) -> Vec<PreflightVerdict> {
    auth.selecting(&items);
    items
        .into_iter()
        .map(|item| match auth.authorize(&item) {
            Ok(a) => {
                let mut item = item;
                item.allocated = a.measured.allocated;
                PreflightVerdict { item, would_move: true, reason: None }
            }
            Err(reason) => PreflightVerdict { item, would_move: false, reason: Some(reason) },
        })
        .collect()
}

/// Fill in measurements, attribution, eligibility and fingerprints for a
/// feature's candidate list.
pub fn prepare(set: &mut CandidateSet, rules: &ProtectionRules, strict: bool) {
    use rayon::prelude::*;
    let scope = set.scope.clone();
    set.items.par_iter_mut().for_each(|i| crate::scanners::merge::enrich(i, rules, &scope, None, strict));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::{History, Recovery};
    use crate::safety::process::ProcessSnapshot;
    use std::fs;
    use std::sync::Mutex;

    struct FolderTrash(PathBuf);
    impl Mover for FolderTrash {
        fn move_to_trash(&self, p: &Path) -> Result<Option<PathBuf>, String> {
            let to = self.0.join(p.file_name().unwrap());
            fs::rename(p, &to).map_err(|e| e.to_string())?;
            Ok(Some(to))
        }
    }
    struct Liar;
    impl Mover for Liar {
        fn move_to_trash(&self, _: &Path) -> Result<Option<PathBuf>, String> {
            Ok(None)
        }
    }
    /// Swaps the file for another one at the last instant.
    struct Racer(PathBuf);
    impl Mover for Racer {
        fn move_to_trash(&self, p: &Path) -> Result<Option<PathBuf>, String> {
            fs::rename(p, self.0.join("real")).unwrap();
            fs::write(p, b"precious").unwrap();
            let to = self.0.join("wrong");
            fs::rename(p, &to).unwrap();
            Ok(Some(to))
        }
    }

    struct Fx {
        root: PathBuf,
        hist: HistoryState,
    }
    impl Fx {
        fn new() -> Self {
            let root = std::env::temp_dir().join(format!("mc-engine-{}", uuid::Uuid::new_v4()));
            fs::create_dir_all(root.join("trash")).unwrap();
            Fx { root: root.canonicalize().unwrap(), hist: HistoryState { store: Mutex::new(Some(History::in_memory().unwrap())), error: None } }
        }
        fn file(&self, name: &str, bytes: &[u8]) -> ScanItem {
            let p = self.root.join(name);
            fs::write(&p, bytes).unwrap();
            let mut set = CandidateSet {
                items: vec![ScanItem::new(p.to_string_lossy().into_owned(), bytes.len() as u64, name, Category::Temp, RiskLevel::SafeToClean, "", "", None)],
                ..Default::default()
            };
            prepare(&mut set, &Default::default(), false);
            set.items.remove(0)
        }
        fn auth(&self) -> Authorizer {
            Authorizer::with_snapshot(Default::default(), CleanupScope::Standard, ProcessSnapshot::empty())
        }
        fn run(&self, items: Vec<ScanItem>, m: &dyn Mover) -> RunResult {
            run(items, "t", &self.auth(), &self.hist, m, &mut |_| {}).unwrap()
        }
    }
    impl Drop for Fx {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    #[test]
    fn moves_records_and_restores() {
        let fx = Fx::new();
        let it = fx.file("a.bin", &[1u8; 9000]);
        let path = PathBuf::from(&it.path);
        let r = fx.run(vec![it], &FolderTrash(fx.root.join("trash")));
        assert!(matches!(r.results[0].outcome, DeletionOutcome::MovedToTrash), "{:?}", r.results[0].outcome);
        assert!(!path.exists() && r.moved_bytes > 0);
        let items = fx.hist.with(|h| h.items(&r.operation_id).map_err(|e| e.to_string())).unwrap();
        #[cfg(unix)]
        {
            assert_eq!(items[0].recovery, Recovery::Restorable);
            fx.hist.with(|h| h.restore(items[0].id)).unwrap();
            assert_eq!(fs::read(&path).unwrap(), vec![1u8; 9000]);
        }
        let _ = (items, Recovery::Gone);
    }

    #[test]
    fn changed_item_is_skipped_and_the_rest_continues() {
        let fx = Fx::new();
        let (a, b) = (fx.file("a", b"aaaa"), fx.file("b", b"bbbb"));
        fs::write(&a.path, b"changed since").unwrap();
        let (pa, pb) = (a.path.clone(), b.path.clone());
        let r = fx.run(vec![a, b], &FolderTrash(fx.root.join("trash")));
        assert!(matches!(r.results[0].outcome, DeletionOutcome::Skipped { .. }));
        assert!(matches!(r.results[1].outcome, DeletionOutcome::MovedToTrash));
        assert!(Path::new(&pa).exists() && !Path::new(&pb).exists());
        let s = fx.hist.with(|h| h.sessions(1).map_err(|e| e.to_string())).unwrap();
        assert_eq!((s[0].moved, s[0].skipped), (1, 1));
    }

    #[test]
    fn success_that_did_not_happen_is_a_failure_with_zero_bytes() {
        let fx = Fx::new();
        let it = fx.file("a", b"aaaa");
        let r = fx.run(vec![it], &Liar);
        #[cfg(unix)]
        assert!(matches!(r.results[0].outcome, DeletionOutcome::Failed { .. }));
        #[cfg(unix)]
        assert_eq!(r.moved_bytes, 0);
        let _ = r;
    }

    #[cfg(unix)]
    #[test]
    fn last_instant_swap_is_detected_and_undone() {
        let fx = Fx::new();
        let it = fx.file("a", b"aaaa");
        let p = PathBuf::from(&it.path);
        let r = fx.run(vec![it], &Racer(fx.root.join("trash")));
        assert!(matches!(&r.results[0].outcome, DeletionOutcome::Failed { reason } if reason.contains("put back")), "{:?}", r.results[0].outcome);
        assert_eq!(fs::read(p).unwrap(), b"precious");
    }

    #[test]
    fn nothing_is_touched_without_a_history() {
        let fx = Fx::new();
        let it = fx.file("a", b"aaaa");
        let p = it.path.clone();
        let off = HistoryState::disabled("test");
        assert!(run(vec![it], "t", &fx.auth(), &off, &FolderTrash(fx.root.join("trash")), &mut |_| {}).is_err());
        assert!(Path::new(&p).exists());
    }

    #[test]
    fn selecting_every_duplicate_is_refused_up_front() {
        let mk = |p: &str| ScanItem::new(p.into(), 1, p, Category::Duplicate, RiskLevel::Review, "", "", None);
        let group = vec!["/a".to_string(), "/b".to_string()];
        let scope = CleanupScope::Duplicates { groups: group.iter().map(|p| (p.clone(), group.clone())).collect() };
        assert!(check_selection(&[mk("/a"), mk("/b")], &scope).unwrap_err().contains("Keep at least one"));
        assert!(check_selection(&[mk("/a")], &scope).is_ok());
        assert!(check_selection(&[mk("/c")], &scope).is_err());
        assert!(check_selection(&[], &CleanupScope::Standard).is_err());
    }
}

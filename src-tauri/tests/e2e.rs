// Phase 13: end-to-end pipeline tests.
//
// These drive the same functions the Tauri commands use — scan, resolve the
// selection, dry run (preflight), clean up — against a throwaway sandbox,
// never the real home folder. They live in their own test binary because
// the positive path points $HOME at the sandbox, which is process-wide.
//
// The real Trash move only runs on Linux, where the trash crate follows
// $HOME/XDG_DATA_HOME into the sandbox. On macOS and Windows the system
// Trash ignores $HOME, so there the tests stop at the dry run.

use maccleanup_lib::commands::{preflight_all, resolve_cleanup_items, scan_blocking, TaskRegistry};
use maccleanup_lib::models::{CleanupRequest, RiskLevel, ScanMode};
use maccleanup_lib::safety::deletion::{DeletionEngine, Options};
use maccleanup_lib::scanners::ScanContext;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

fn sandbox(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("mc-e2e-{}-{}", name, std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir.canonicalize().unwrap()
}

fn ctx(mode: ScanMode, root: Option<PathBuf>) -> ScanContext {
    let cancel = Arc::new(AtomicBool::new(false));
    ScanContext::new(uuid_like(), mode, root, cancel, None)
}

fn uuid_like() -> String {
    format!("e2e-{}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos())
}

/// A sparse file: reports `bytes` in size without using real disk.
fn write(path: &Path, bytes: u64) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::File::create(path).unwrap().set_len(bytes).unwrap();
}

/// Folder scan → large file found → it is Protected, so both the dry run
/// and the cleanup refuse it and the file is still there afterwards.
#[test]
fn folder_scan_large_file_is_never_cleaned() {
    let root = sandbox("folder");
    let big = root.join("video.mov");
    let f = fs::File::create(&big).unwrap();
    f.set_len(12 * 1024 * 1024).unwrap(); // sparse: no real disk use
    drop(f);

    let c = ctx(ScanMode::CustomFolder, Some(root.clone())).with_large_file_threshold(10 * 1024 * 1024);
    let report = scan_blocking(&c, ScanMode::CustomFolder, chrono::Utc::now());
    assert!(!report.coverage.scanners_cancelled);
    let item = report.items.iter().find(|i| Path::new(&i.path) == big).expect("large file found");
    assert_eq!(item.risk, RiskLevel::Protected);
    assert!(item.fingerprint.is_some(), "every item is fingerprinted at scan time");

    let req = CleanupRequest { session_id: report.session_id.clone(), item_ids: vec![item.id.clone()] };
    let items = resolve_cleanup_items(Some(&report), &req).unwrap();
    let verdicts = preflight_all(items.clone());
    assert!(!verdicts[0].would_move, "dry run refuses a Protected item");

    let results = DeletionEngine::move_batch_to_trash(items, Options::default());
    assert!(matches!(results[0].outcome, maccleanup_lib::models::DeletionOutcome::Skipped { .. }));
    assert!(big.exists(), "the file is untouched");
    let _ = fs::remove_dir_all(&root);
}

/// A selection from an older scan, or an id that isn't in the report, is
/// rejected before any filesystem work.
#[test]
fn stale_or_unknown_selection_is_rejected() {
    let root = sandbox("stale");
    let f = fs::File::create(root.join("a.bin")).unwrap();
    f.set_len(11 * 1024 * 1024).unwrap();
    drop(f);
    let c = ctx(ScanMode::CustomFolder, Some(root.clone())).with_large_file_threshold(10 * 1024 * 1024);
    let report = scan_blocking(&c, ScanMode::CustomFolder, chrono::Utc::now());
    let id = report.items[0].id.clone();

    let stale = CleanupRequest { session_id: "older-scan".into(), item_ids: vec![id] };
    assert!(resolve_cleanup_items(Some(&report), &stale).is_err());
    let unknown = CleanupRequest { session_id: report.session_id.clone(), item_ids: vec!["nope".into()] };
    assert!(resolve_cleanup_items(Some(&report), &unknown).is_err());
    let none = CleanupRequest { session_id: report.session_id.clone(), item_ids: vec![] };
    assert!(resolve_cleanup_items(None, &none).is_err());
    let _ = fs::remove_dir_all(&root);
}

/// A scan that was stopped says so in its coverage.
#[test]
fn cancelled_scan_is_reported_as_cancelled() {
    let root = sandbox("cancel");
    let cancel = Arc::new(AtomicBool::new(true));
    let c = ScanContext::new(uuid_like(), ScanMode::CustomFolder, Some(root.clone()), cancel, None);
    let report = scan_blocking(&c, ScanMode::CustomFolder, chrono::Utc::now());
    assert!(report.coverage.scanners_cancelled);
    assert!(report.items.is_empty());
    let _ = fs::remove_dir_all(&root);
}

/// Report tasks: stopping one leaves the others running, and a re-run of
/// the same task stops the older run.
#[test]
fn task_registry_cancels_by_name() {
    let reg = TaskRegistry::default();
    let a = reg.begin("duplicates");
    let b = reg.begin("media");
    assert!(reg.cancel("duplicates"));
    assert!(a.load(Ordering::Relaxed));
    assert!(!b.load(Ordering::Relaxed));
    assert!(!reg.cancel("storage"), "nothing called storage is running");

    let b2 = reg.begin("media");
    assert!(b.load(Ordering::Relaxed), "re-running a task stops the older run");
    reg.finish("media", &b); // the old run finishing must not drop the new entry
    assert_eq!(reg.running(), vec!["duplicates".to_string(), "media".to_string()]);
    reg.finish("media", &b2);
    reg.finish("duplicates", &a);
    assert!(reg.running().is_empty());
}

/// The full happy path in a sandboxed home: Quick scan finds the npm
/// cache as Safe → dry run passes → a change after the scan is caught →
/// re-scan → cleanup moves it to the (sandboxed) Trash, never deletes.
#[cfg(target_os = "linux")]
#[test]
fn quick_scan_dry_run_and_trash_in_sandboxed_home() {
    let home = sandbox("home");
    std::env::set_var("HOME", &home);
    std::env::set_var("XDG_DATA_HOME", home.join(".local/share"));
    let npm = home.join(".npm");
    write(&npm.join("_cacache/content-v2/sha512/aa/blob"), 12 * 1024 * 1024); // npm cache only counts at ≥ 10 MB
    write(&npm.join("_cacache/index-v5/bb/entry"), 2048);

    let report = scan_blocking(&ctx(ScanMode::Quick, None), ScanMode::Quick, chrono::Utc::now());
    let item = report
        .items
        .iter()
        .find(|i| Path::new(&i.path) == npm)
        .unwrap_or_else(|| panic!("npm cache not found in {:?}", report.items.iter().map(|i| &i.path).collect::<Vec<_>>()));
    assert_eq!(item.risk, RiskLevel::SafeToClean);
    // Nothing from the real home was reported (the system temp folder is
    // shared, so it may appear; it is not under anyone's home).
    let tmp = std::env::temp_dir().canonicalize().unwrap();
    for i in &report.items {
        let p = Path::new(&i.path);
        assert!(p.starts_with(&home) || p.starts_with(&tmp) || p == Path::new("/tmp"), "item outside sandbox: {}", i.path);
    }

    let req = CleanupRequest { session_id: report.session_id.clone(), item_ids: vec![item.id.clone()] };
    let items = resolve_cleanup_items(Some(&report), &req).unwrap();
    let v = preflight_all(items.clone());
    assert!(v[0].would_move, "dry run passes: {:?}", v[0].reason);
    assert!(npm.exists(), "a dry run moves nothing");

    // The folder grows >10× after the scan → the size check refuses it.
    write(&npm.join("_cacache/content-v2/sha512/cc/huge"), 200 * 1024 * 1024);
    let r = DeletionEngine::move_batch_to_trash(items, Options::default());
    assert!(matches!(r[0].outcome, maccleanup_lib::models::DeletionOutcome::Skipped { .. }), "{:?}", r[0].outcome);
    assert!(npm.exists());

    // Re-scan, then the real cleanup goes to the Trash.
    let report = scan_blocking(&ctx(ScanMode::Quick, None), ScanMode::Quick, chrono::Utc::now());
    let item = report.items.iter().find(|i| Path::new(&i.path) == npm).unwrap();
    let req = CleanupRequest { session_id: report.session_id.clone(), item_ids: vec![item.id.clone()] };
    let items = resolve_cleanup_items(Some(&report), &req).unwrap();
    let r = DeletionEngine::move_batch_to_trash(items, Options::default());
    assert!(matches!(r[0].outcome, maccleanup_lib::models::DeletionOutcome::MovedToTrash), "{:?}", r[0].outcome);
    assert!(!npm.exists());
    let trashed = home.join(".local/share/Trash/files");
    assert!(
        fs::read_dir(&trashed).map(|d| d.count() > 0).unwrap_or(false),
        "the item is in the sandbox Trash, not deleted"
    );

    // Phase 14: a duplicate scan of the whole home never reads inside
    // credential folders, even though they hold identical files.
    use maccleanup_lib::scanners::duplicates::{build_with, DupOptions, DupRoot};
    let key = vec![3u8; 2 * 1024 * 1024];
    for p in [".ssh/id_a", ".ssh/id_b", "Downloads/a.bin", "Downloads/b.bin"] {
        fs::create_dir_all(home.join(p).parent().unwrap()).unwrap();
        fs::write(home.join(p), &key).unwrap();
    }
    let r = build_with(
        &ctx(ScanMode::Deep, None),
        &[DupRoot { label: "home".into(), path: home.clone() }],
        &DupOptions::default(),
    );
    let paths: Vec<&str> = r.groups.iter().flat_map(|g| g.files.iter().map(|f| f.path.as_str())).collect();
    assert!(paths.iter().any(|p| p.ends_with("Downloads/a.bin")), "{:?}", paths);
    assert!(!paths.iter().any(|p| p.contains("/.ssh/")), "credential folder was read: {:?}", paths);
    let _ = fs::remove_dir_all(&home);
}

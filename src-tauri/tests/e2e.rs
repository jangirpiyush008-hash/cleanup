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
    let _home = HOME.lock().unwrap_or_else(|p| p.into_inner());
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

/// Tests that point HOME at a sandbox take turns.
#[cfg(target_os = "linux")]
static HOME: std::sync::Mutex<()> = std::sync::Mutex::new(());

// ─── v4 ───────────────────────────────────────────────────────────

/// A repeated id (or two rows for one path) must neither overflow nor clean
/// something twice.
#[test]
fn repeated_ids_resolve_to_one_item() {
    use maccleanup_lib::commands::SessionState;
    use maccleanup_lib::engine::CandidateSet;
    use maccleanup_lib::models::{Category, ScanItem};
    let it = ScanItem::new("/x/y".into(), 1, "y", Category::Temp, RiskLevel::SafeToClean, "", "", None);
    let st = SessionState::default();
    st.keep_set(CandidateSet { session_id: "s".into(), items: vec![it.clone(), it.clone()], ..Default::default() });
    let req = CleanupRequest { session_id: "s".into(), item_ids: vec![it.id.clone(), it.id.clone()] };
    assert_eq!(st.resolve(&req).unwrap().items.len(), 1);
    // An older list is dropped once newer ones push it out, and then refused.
    for i in 0..8 {
        st.keep_set(CandidateSet { session_id: format!("n{}", i), ..Default::default() });
    }
    assert!(st.resolve(&req).is_err());
}

/// Duplicate review from the finder to the Trash: all copies refused, one
/// copy goes, and a copy whose twin changed meanwhile stays.
#[cfg(target_os = "linux")]
#[test]
fn duplicate_review_keeps_a_verified_copy() {
    use maccleanup_lib::commands_v4::duplicate_set;
    use maccleanup_lib::engine::{run, Mover};
    use maccleanup_lib::history::{History, HistoryState};
    use maccleanup_lib::models::DeletionOutcome;
    use maccleanup_lib::safety::{authorize::Authorizer, process::ProcessSnapshot};
    use maccleanup_lib::scanners::duplicates::{build_with, DupOptions, DupRoot};
    struct Folder(PathBuf);
    impl Mover for Folder {
        fn move_to_trash(&self, p: &Path) -> Result<Option<PathBuf>, String> {
            let to = self.0.join(p.file_name().unwrap());
            fs::rename(p, &to).map_err(|e| e.to_string())?;
            Ok(Some(to))
        }
    }
    // Only files under the home folder qualify, so this has its own home.
    let _home = HOME.lock().unwrap_or_else(|p| p.into_inner());
    let base = sandbox("dup-home");
    std::env::set_var("HOME", &base);
    let docs = base.join("Docs");
    fs::create_dir_all(base.join("trash")).unwrap();
    for (f, c) in [("a.bin", 1u8), ("a copy.bin", 1), ("b.bin", 2), ("b copy.bin", 2)] {
        fs::create_dir_all(&docs).unwrap();
        fs::write(docs.join(f), vec![c; 200_000]).unwrap();
    }
    let c = ctx(ScanMode::Deep, None);
    let r = build_with(&c, &[DupRoot { label: "t".into(), path: docs.clone() }], &DupOptions { min_size: 1000, ..Default::default() });
    let set = duplicate_set(&r, &Default::default());
    assert_eq!(set.items.len(), 4);
    assert!(set.items.iter().all(|i| i.eligible), "{:?}", set.items.iter().map(|i| &i.skip_reason).collect::<Vec<_>>());
    let hist = HistoryState { store: std::sync::Mutex::new(Some(History::in_memory().unwrap())), error: None };
    let auth = Authorizer::with_snapshot(Default::default(), set.scope.clone(), ProcessSnapshot::empty());
    let go = |items| run(items, "dups", &auth, &hist, &Folder(base.join("trash")), &mut |_| {});
    let get = |n: &str| set.items.iter().find(|i| i.path.ends_with(n)).unwrap().clone();

    assert!(go(set.items.clone()).is_err(), "every copy selected");
    // b's twin changes after the scan: no verified copy is left.
    fs::write(docs.join("b.bin"), vec![3u8; 200_000]).unwrap();
    let out = go(vec![get("/a copy.bin"), get("/b copy.bin")]).unwrap();
    let ok: Vec<bool> = out.results.iter().map(|r| matches!(r.outcome, DeletionOutcome::MovedToTrash)).collect();
    assert_eq!(ok, [true, false], "{:?}", out.results.iter().map(|r| &r.outcome).collect::<Vec<_>>());
    assert!(docs.join("a.bin").exists() && !docs.join("a copy.bin").exists() && docs.join("b copy.bin").exists());
    fs::remove_dir_all(base).unwrap();
}

/// Real macOS: a throwaway app in ~/Applications with its data, planned,
/// uninstalled into the real Trash, found there, and put back.
/// Run by CI with `--ignored`; it creates and removes only its own files.
#[cfg(target_os = "macos")]
#[test]
#[ignore = "uses the real Trash; run in CI"]
fn macos_uninstall_and_restore_a_fixture_app() {
    use maccleanup_lib::app_manager::uninstall_plan;
    use maccleanup_lib::engine::{run, SystemTrash};
    use maccleanup_lib::history::{History, HistoryState, Recovery};
    use maccleanup_lib::safety::authorize::Authorizer;
    let home = maccleanup_lib::platform::home();
    let tag = uuid_like().replace('-', "");
    let (name, id) = (format!("MBFixture{}", tag), format!("dev.macbot.fixture{}", tag));
    let app = home.join("Applications").join(format!("{}.app", name));
    let caches = home.join("Library/Caches").join(&id);
    let pref = home.join("Library/Preferences").join(format!("{}.plist", id));
    fs::create_dir_all(app.join("Contents")).unwrap();
    fs::write(app.join("Contents/Info.plist"), format!("<?xml version=\"1.0\"?><plist version=\"1.0\"><dict><key>CFBundleIdentifier</key><string>{}</string><key>CFBundleName</key><string>{}</string></dict></plist>", id, name)).unwrap();
    fs::create_dir_all(&caches).unwrap();
    fs::write(caches.join("blob"), vec![1u8; 50_000]).unwrap();
    fs::write(&pref, b"x").unwrap();

    let set = uninstall_plan(&app, &Default::default(), &[]).unwrap();
    let paths: Vec<_> = set.items.iter().map(|i| (i.path.clone(), i.eligible, i.skip_reason.clone())).collect();
    println!("plan: {:#?}", paths);
    assert_eq!(set.items.iter().filter(|i| i.eligible).count(), 3);
    let hist = HistoryState { store: std::sync::Mutex::new(Some(History::in_memory().unwrap())), error: None };
    let auth = Authorizer::new(Default::default(), set.scope.clone());
    let out = run(set.items, &set.title, &auth, &hist, &SystemTrash, &mut |r| println!("{} {:?}", r.item.path, r.outcome)).unwrap();
    assert!(!app.exists() && !caches.exists() && !pref.exists());
    let items = hist.with(|h| h.items(&out.operation_id).map_err(|e| e.to_string())).unwrap();
    for i in &items {
        println!("{} -> {:?} {:?}", i.path, i.trash_path, i.recovery);
        assert_eq!(i.recovery, Recovery::Restorable);
        hist.with(|h| h.restore(i.id)).unwrap();
    }
    assert!(app.join("Contents/Info.plist").exists() && caches.join("blob").exists() && pref.exists());
    fs::remove_dir_all(app).unwrap();
    fs::remove_dir_all(caches).unwrap();
    fs::remove_file(pref).unwrap();
}

/// Similar photos: a chain A~B~C where A and C don't look alike. Removing a
/// photo needs a direct, unchanged look-alike that isn't selected itself.
#[cfg(target_os = "linux")]
#[test]
fn similar_photo_review_keeps_a_lookalike() {
    use maccleanup_lib::commands_v4::similar_set;
    use maccleanup_lib::engine::{check_selection, run, Mover};
    use maccleanup_lib::history::{History, HistoryState};
    use maccleanup_lib::models::*;
    use maccleanup_lib::safety::{authorize::Authorizer, process::ProcessSnapshot};
    use maccleanup_lib::scanners::near_duplicates::{build_with, NearOptions, NearRoot};
    struct Folder(PathBuf);
    impl Mover for Folder {
        fn move_to_trash(&self, p: &Path) -> Result<Option<PathBuf>, String> {
            let to = self.0.join(p.file_name().unwrap());
            fs::rename(p, &to).map_err(|e| e.to_string())?;
            Ok(Some(to))
        }
    }
    let _home = HOME.lock().unwrap_or_else(|p| p.into_inner());
    let base = sandbox("similar-home");
    std::env::set_var("HOME", &base);
    let pics = base.join("Pics");
    fs::create_dir_all(&pics).unwrap();
    fs::create_dir_all(base.join("trash")).unwrap();
    let photo = image::RgbImage::from_fn(640, 480, |x, y| {
        let v = ((x as f32 / 53.0).sin() * 60.0 + (y as f32 / 41.0).cos() * 60.0 + 128.0) as u8;
        image::Rgb([v, v.wrapping_add((x % 7) as u8), 255 - v])
    });
    photo.save(pics.join("big.png")).unwrap();
    image::imageops::resize(&photo, 480, 360, image::imageops::FilterType::Triangle).save(pics.join("small.png")).unwrap();
    image::imageops::resize(&photo, 320, 240, image::imageops::FilterType::Triangle).save(pics.join("tiny.png")).unwrap();
    let c = ctx(ScanMode::Deep, None);
    let mut r = build_with(&c, &[NearRoot { label: "t".into(), path: pics.clone() }], &NearOptions { min_size: 100, ..Default::default() });
    assert_eq!((r.groups.len(), r.groups[0].files.len()), (1, 3));

    let get = |set: &maccleanup_lib::engine::CandidateSet, n: &str| set.items.iter().find(|i| i.path.ends_with(n)).unwrap().clone();
    // The chain, by hand: big and tiny are each within 8 bits of small only.
    for f in &mut r.groups[0].files {
        f.dhash = format!("{:016x}", if f.path.ends_with("big.png") { 0u64 } else if f.path.ends_with("small.png") { 0xff } else { 0xffff });
    }
    let (chain, peers) = similar_set(&r, &Default::default());
    assert!(chain.items.iter().all(|i| i.eligible && i.risk == RiskLevel::Review), "{:?}", chain.items.iter().map(|i| &i.skip_reason).collect::<Vec<_>>());
    assert_eq!(peers[&get(&chain, "big.png").id], [get(&chain, "small.png").id.clone()]);
    assert!(check_selection(&[get(&chain, "big.png"), get(&chain, "small.png")], &chain.scope).unwrap_err().contains("Keep at least one"));
    assert!(check_selection(&[get(&chain, "big.png"), get(&chain, "tiny.png")], &chain.scope).is_ok());

    let hist = HistoryState { store: std::sync::Mutex::new(Some(History::in_memory().unwrap())), error: None };
    let auth = Authorizer::with_snapshot(Default::default(), chain.scope.clone(), ProcessSnapshot::empty());
    let go = |i: ScanItem| run(vec![i], "similar", &auth, &hist, &Folder(base.join("trash")), &mut |_| {}).unwrap().results.remove(0).outcome;
    assert!(matches!(go(get(&chain, "tiny.png")), DeletionOutcome::MovedToTrash));
    // The photo that would stay was replaced after the comparison.
    fs::write(pics.join("small.png"), b"something else").unwrap();
    assert!(matches!(go(get(&chain, "big.png")), DeletionOutcome::Skipped { reason } if reason.contains("No unchanged similar photo")));
    assert!(pics.join("big.png").exists() && !pics.join("tiny.png").exists());
    fs::remove_dir_all(base).unwrap();
}

/// A cache folder on a read-only disk: measured, refused with a clear
/// reason, and still there. Mounts its own small disk below `at`.
#[cfg(unix)]
fn read_only_disk_is_refused(file: &Path) {
    use maccleanup_lib::engine::{preview, prepare, CandidateSet};
    use maccleanup_lib::models::{Category, RiskLevel, ScanItem};
    use maccleanup_lib::safety::{authorize::{Authorizer, CleanupScope}, process::ProcessSnapshot};
    let mut set = CandidateSet { items: vec![ScanItem::new(file.to_string_lossy().into_owned(), 5000, "c", Category::Temp, RiskLevel::SafeToClean, "", "", None)], ..Default::default() };
    prepare(&mut set, &Default::default(), false);
    println!("read-only: size {} allocated {:?} eligible {} {:?}", set.items[0].size, set.items[0].allocated, set.items[0].eligible, set.items[0].skip_reason);
    let v = preview(set.items, &Authorizer::with_snapshot(Default::default(), CleanupScope::Standard, ProcessSnapshot::empty()));
    println!("verdict {:?}", v[0].reason);
    assert!(!v[0].would_move && file.exists());
    assert!(v[0].reason.as_deref().unwrap().contains("read-only"));
}

#[cfg(target_os = "linux")]
#[test]
fn read_only_disk_linux() {
    let base = sandbox("ro");
    let disk = base.join("disk");
    fs::create_dir_all(&disk).unwrap();
    let mount = |args: &[&str]| std::process::Command::new("mount").args(args).arg(&disk).output().map_or(false, |o| o.status.success());
    if !mount(&["-t", "tmpfs", "tmpfs"]) {
        fs::remove_dir_all(base).unwrap();
        return println!("SKIPPED: this account can't mount a disk");
    }
    write(&disk.join("cache/blob"), 5000);
    let ro = mount(&["-o", "remount,ro"]);
    let r = std::panic::catch_unwind(|| read_only_disk_is_refused(&disk.join("cache")));
    std::process::Command::new("umount").arg(&disk).status().unwrap();
    fs::remove_dir_all(base).unwrap();
    assert!(ro);
    r.unwrap();
}

/// Real macOS, with a disk image it makes, mounts read-only and removes.
#[cfg(target_os = "macos")]
#[test]
#[ignore = "mounts a disk image; run in CI"]
fn macos_read_only_disk_image() {
    let base = sandbox("ro");
    let (src, img, disk) = (base.join("src"), base.join("d.dmg"), base.join("disk"));
    fs::create_dir_all(&disk).unwrap();
    write(&src.join("cache/blob"), 5000);
    let hdi = |a: &[&std::ffi::OsStr]| std::process::Command::new("/usr/bin/hdiutil").args(a).output().unwrap();
    let s = std::ffi::OsStr::new;
    let made = hdi(&[s("create"), s("-srcfolder"), src.as_os_str(), s("-format"), s("UDRO"), img.as_os_str()]);
    assert!(made.status.success(), "{:?}", made);
    let on = hdi(&[s("attach"), s("-readonly"), s("-nobrowse"), s("-mountpoint"), disk.as_os_str(), img.as_os_str()]);
    assert!(on.status.success(), "{:?}", on);
    let r = std::panic::catch_unwind(|| read_only_disk_is_refused(&disk.join("cache")));
    let off = hdi(&[s("detach"), s("-force"), disk.as_os_str()]);
    assert!(off.status.success(), "{:?}", off);
    fs::remove_dir_all(base).unwrap();
    r.unwrap();
}

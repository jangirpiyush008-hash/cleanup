// v4: the deletion authorization pipeline.
//
// Every destructive request in MacBot (cleanup, uninstall, duplicate review,
// build artifacts, assistant) ends here, once per item, immediately before
// the move. The order is cheap → expensive, and the first refusal wins:
//
//   selection     the item was explicitly selected (checked by the caller
//                 against the scan session) and is marked eligible
//   classification SAFE or REVIEW only; UNKNOWN and PROTECTED never pass
//   user rules    the user's own protected folders and apps
//   preflight     DeletionEngine: risk, path policy, existence, not a link,
//                 owner, canonical path re-check, fingerprint (device, inode,
//                 size, mtime, content), size drift
//   in use        the named app is running, or any program runs from, works
//                 in, or has a file open below the path
//   scope check   duplicates: a verified copy must remain; similar photos:
//                 an unchanged look-alike that isn't selected must remain
//   place         the folder it is in can be changed (not a read-only disk)
//   measure       allocated bytes right now, for the record
//
// "The safe outcome is to leave a file untouched": anything that can't be
// established is a refusal.

use crate::models::{SafetyClass, ScanItem};
use crate::safety::deletion::{DeletionEngine, Options};
use crate::safety::measure::{measure_tree, Measured};
use crate::safety::process::ProcessSnapshot;
use crate::safety::protected_paths::PathScope;
use crate::safety::rules::ProtectionRules;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// Which feature is asking. Set by the backend when it builds the list.
#[derive(Debug, Clone, Default)]
pub enum CleanupScope {
    #[default]
    Standard,
    /// Uninstalling one app: that bundle, and only that one, may use the
    /// app-bundle door; everything else follows the standard policy.
    Uninstall { bundle: PathBuf },
    /// Duplicate review: item path → every path in its group.
    Duplicates { groups: HashMap<String, Vec<String>> },
    /// Similar photos: item path → the photos that directly look like it.
    /// Not the whole group: in a chain, the ends may look quite different.
    SimilarPhotos { peers: HashMap<String, Vec<Peer>> },
}

/// A photo as it was when it was compared.
#[derive(Debug, Clone, PartialEq)]
pub struct Peer {
    pub path: String,
    size: u64,
    modified: Option<std::time::SystemTime>,
    identity: Option<(u64, u64)>,
}

impl Peer {
    pub fn capture(path: &str) -> Option<Self> {
        let m = std::fs::symlink_metadata(path).ok().filter(|m| m.is_file())?;
        Some(Self { path: path.into(), size: m.len(), modified: m.modified().ok(), identity: crate::platform::trash::identity(Path::new(path)) })
    }
}

impl CleanupScope {
    pub fn kind(&self) -> &'static str {
        match self {
            CleanupScope::Standard => "cleanup",
            CleanupScope::Uninstall { .. } => "uninstall",
            CleanupScope::Duplicates { .. } => "duplicates",
            CleanupScope::SimilarPhotos { .. } => "similar-photos",
        }
    }

    fn path_scope(&self, item: &ScanItem) -> PathScope {
        match self {
            CleanupScope::Standard => PathScope::Standard,
            CleanupScope::Uninstall { bundle } if Path::new(&item.path) == bundle => PathScope::AppBundle,
            CleanupScope::Uninstall { .. } => PathScope::Standard,
            CleanupScope::Duplicates { .. } | CleanupScope::SimilarPhotos { .. } => PathScope::DuplicateCopy,
        }
    }
}

pub struct Authorizer {
    rules: ProtectionRules,
    scope: CleanupScope,
    procs: Mutex<ProcessSnapshot>,
    /// Tests pin a snapshot; the app always refreshes.
    refresh: bool,
    /// Everything selected in this operation: none of it counts as "kept".
    leaving: Mutex<HashSet<String>>,
}

#[derive(Debug)]
pub struct Authorized {
    pub canonical: PathBuf,
    pub measured: Measured,
}

impl Authorizer {
    pub fn new(rules: ProtectionRules, scope: CleanupScope) -> Self {
        Self { rules, scope, procs: Mutex::new(ProcessSnapshot::take()), refresh: true, leaving: Default::default() }
    }

    pub fn with_snapshot(rules: ProtectionRules, scope: CleanupScope, snap: ProcessSnapshot) -> Self {
        Self { rules, scope, procs: Mutex::new(snap), refresh: false, leaving: Default::default() }
    }

    pub fn selecting(&self, items: &[ScanItem]) {
        *self.leaving.lock().unwrap_or_else(|p| p.into_inner()) = items.iter().map(|i| i.path.clone()).collect();
    }

    pub fn scope(&self) -> &CleanupScope {
        &self.scope
    }

    /// The checks that need no scan-time state; used while listing items so
    /// the UI can show why something is not selectable.
    pub fn static_refusal(rules: &ProtectionRules, scope: &CleanupScope, item: &ScanItem) -> Option<String> {
        use crate::models::RiskLevel;
        use crate::safety::protected_paths::{ProtectedPaths, Verdict};
        if item.risk == RiskLevel::Protected {
            return Some("Protected: shown for information only.".into());
        }
        match item.classification {
            SafetyClass::Safe | SafetyClass::Review => {}
            _ => return Some("Not recognised, so it is treated as protected.".into()),
        }
        if let Some(r) = rules.blocks(Path::new(&item.path), item.app.as_deref()) {
            return Some(r);
        }
        match ProtectedPaths::check_scope(scope.path_scope(item), &item.path) {
            Verdict::Ok => None,
            Verdict::Blocked(r) => Some(r),
        }
    }

    pub fn authorize(&self, item: &ScanItem) -> Result<Authorized, String> {
        if let Some(r) = Self::static_refusal(&self.rules, &self.scope, item) {
            return Err(r);
        }
        let opts = Options { scope: self.scope.path_scope(item), ..Default::default() };
        let canonical = DeletionEngine::preflight(item, &opts)?;
        // The rules are checked again on the resolved path.
        if let Some(r) = self.rules.blocks(&canonical, item.app.as_deref()) {
            return Err(r);
        }
        {
            let mut snap = self.procs.lock().map_err(|_| "Couldn't check running programs.".to_string())?;
            if self.refresh && snap.is_stale() {
                *snap = ProcessSnapshot::take();
            }
            if let Some(app) = &item.requires_app_closed {
                if snap.app_running(app).is_some() {
                    return Err(format!("{} is running. Quit it first.", app));
                }
            }
            if let Some((p, why)) = snap.user_of(&canonical) {
                return Err(format!("In use: {} {}.", p.name, why));
            }
        }
        if let CleanupScope::Duplicates { groups } = &self.scope {
            let group = groups.get(&item.path).ok_or("This file is not part of a reviewed duplicate group.")?;
            verified_twin(&canonical, &self.staying(group, |p| p))?;
        }
        if let CleanupScope::SimilarPhotos { peers } = &self.scope {
            let like = peers.get(&item.path).ok_or("This photo is not part of a reviewed group.")?;
            let me = Peer::capture(&canonical.to_string_lossy());
            // The kept photo must be the very file that was compared.
            let kept = self.staying(like, |p| &p.path).into_iter().any(|p| {
                let now = Peer::capture(&p.path);
                now.as_ref() == Some(p) && now.as_ref().and_then(|n| n.identity).zip(me.as_ref().and_then(|m| m.identity)).map_or(cfg!(not(unix)), |(a, b)| a != b)
            });
            if !kept {
                return Err("No unchanged similar photo would stay, so this one is kept.".into());
            }
        }
        writable_place(&canonical)?;
        let measured = measure_tree(&canonical).map_err(|e| format!("Couldn't measure it right before moving: {}", e))?;
        Ok(Authorized { canonical, measured })
    }
}

impl Authorizer {
    fn staying<'a, T>(&self, all: &'a [T], path: impl Fn(&T) -> &String) -> Vec<&'a T> {
        let gone = self.leaving.lock().unwrap_or_else(|p| p.into_inner());
        all.iter().filter(|x| !gone.contains(path(x))).collect()
    }
}

/// Moving something changes the folder it is in, so that must be writable.
/// Says why in plain words instead of letting the move fail half-way.
#[cfg(unix)]
fn writable_place(item: &Path) -> Result<(), String> {
    use std::os::unix::ffi::OsStrExt;
    let dir = item.parent().ok_or("It has no folder.")?;
    let c = std::ffi::CString::new(dir.as_os_str().as_bytes()).map_err(|_| "Unusable path.".to_string())?;
    // SAFETY: a valid NUL-terminated path; access(2) only reads it.
    if unsafe { libc::access(c.as_ptr(), libc::W_OK) } == 0 {
        return Ok(());
    }
    Err(if std::io::Error::last_os_error().raw_os_error() == Some(libc::EROFS) { "This disk is read-only.".into() } else { "You don't have permission to move things out of this folder.".into() })
}
#[cfg(not(unix))]
fn writable_place(_: &Path) -> Result<(), String> {
    Ok(())
}

/// Another file of the group must exist right now, be a different object
/// on disk, and hold exactly the same bytes.
fn verified_twin(item: &Path, group: &[&String]) -> Result<PathBuf, String> {
    let me = crate::platform::trash::identity(item);
    for other in group {
        let o = Path::new(other);
        let Ok(oc) = std::fs::canonicalize(o) else { continue };
        if oc == item || std::fs::symlink_metadata(o).map_or(true, |m| !m.is_file()) {
            continue;
        }
        if me.is_some() && crate::platform::trash::identity(&oc) == me {
            continue; // a hard link: the same file, not a second copy
        }
        if same_bytes(item, &oc).unwrap_or(false) {
            return Ok(oc);
        }
    }
    Err("No other identical copy remains, so this one is kept.".into())
}

fn same_bytes(a: &Path, b: &Path) -> std::io::Result<bool> {
    use std::io::Read;
    let (mut fa, mut fb) = (std::fs::File::open(a)?, std::fs::File::open(b)?);
    if fa.metadata()?.len() != fb.metadata()?.len() {
        return Ok(false);
    }
    let (mut ba, mut bb) = (vec![0u8; 1 << 20], vec![0u8; 1 << 20]);
    loop {
        let n = fa.read(&mut ba)?;
        if n == 0 {
            return Ok(fb.read(&mut bb)? == 0);
        }
        fb.read_exact(&mut bb[..n])?;
        if ba[..n] != bb[..n] {
            return Ok(false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{Category, RiskLevel};
    use crate::safety::process::ProcInfo;
    use std::fs;

    fn tmp() -> PathBuf {
        let d = std::env::temp_dir().join(format!("mc-auth-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&d).unwrap();
        d.canonicalize().unwrap()
    }

    fn item(p: &Path, risk: RiskLevel) -> ScanItem {
        let size = measure_tree(p).map(|m| m.logical).unwrap_or(0);
        let mut i = ScanItem::new(p.to_string_lossy().into_owned(), size, "t", Category::Temp, risk, "", "", None);
        i.fingerprint = crate::safety::fingerprint::capture(p);
        i
    }

    fn auth(rules: ProtectionRules, snap: ProcessSnapshot) -> Authorizer {
        Authorizer::with_snapshot(rules, CleanupScope::Standard, snap)
    }

    #[test]
    fn plain_item_is_authorized_and_measured() {
        let d = tmp();
        fs::write(d.join("a"), vec![7u8; 5000]).unwrap();
        let a = auth(Default::default(), ProcessSnapshot::empty()).authorize(&item(&d, RiskLevel::SafeToClean)).unwrap();
        assert_eq!((a.canonical, a.measured.logical), (d.clone(), 5000));
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn unknown_and_protected_never_pass() {
        let d = tmp();
        fs::write(d.join("a"), b"x").unwrap();
        let mut i = item(&d, RiskLevel::Review);
        i.classification = SafetyClass::Unclassified;
        let a = auth(Default::default(), ProcessSnapshot::empty());
        assert!(a.authorize(&i).unwrap_err().contains("Not recognised"));
        assert!(a.authorize(&item(&d, RiskLevel::Protected)).is_err());
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn user_rule_beats_safe() {
        let d = tmp();
        fs::write(d.join("a"), b"x").unwrap();
        let rules = ProtectionRules { paths: vec![d.join("a").to_string_lossy().into_owned()], apps: vec![] };
        let e = auth(rules, ProcessSnapshot::empty()).authorize(&item(&d, RiskLevel::SafeToClean)).unwrap_err();
        assert!(e.contains("you protected"), "{}", e);
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn running_owner_or_open_file_refuses() {
        let d = tmp();
        fs::write(d.join("a"), b"x").unwrap();
        let proc = ProcInfo { pid: 9, name: "Demo".into(), exe: Some("/Applications/Demo.app/Contents/MacOS/Demo".into()), cwd: None };
        let mut snap = ProcessSnapshot::empty();
        snap.procs.push(proc);
        let mut i = item(&d, RiskLevel::SafeToClean);
        i.requires_app_closed = Some("Demo".into());
        assert!(auth(Default::default(), snap.clone()).authorize(&i).unwrap_err().contains("Quit it first"));
        i.requires_app_closed = None;
        assert!(auth(Default::default(), snap.clone()).authorize(&i).is_ok());
        snap.open_files.push((d.join("a"), 0));
        assert!(auth(Default::default(), snap).authorize(&i).unwrap_err().contains("In use"));
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn twin_must_exist_be_separate_and_identical() {
        let d = tmp();
        let (a, b, c) = (d.join("a"), d.join("b"), d.join("c"));
        fs::write(&a, b"same").unwrap();
        fs::write(&b, b"same").unwrap();
        fs::write(&c, b"diff").unwrap();
        let s = |p: &Path| p.to_string_lossy().into_owned();
        assert_eq!(verified_twin(&a, &[&s(&a), &s(&b)]).unwrap(), b);
        assert!(verified_twin(&a, &[&s(&a), &s(&c)]).is_err(), "different contents");
        fs::remove_file(&b).unwrap();
        assert!(verified_twin(&a, &[&s(&a), &s(&b)]).is_err(), "twin is gone");
        #[cfg(unix)]
        {
            fs::hard_link(&a, &b).unwrap();
            assert!(verified_twin(&a, &[&s(&a), &s(&b)]).is_err(), "a hard link is not a copy");
        }
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn uninstall_scope_opens_the_app_door_for_one_bundle_only() {
        let scope = CleanupScope::Uninstall { bundle: "/Applications/Foo.app".into() };
        let mk = |p: &str| ScanItem::new(p.into(), 1, "x", Category::Application, RiskLevel::Review, "", "", None);
        assert_eq!(scope.path_scope(&mk("/Applications/Foo.app")), PathScope::AppBundle);
        assert_eq!(scope.path_scope(&mk("/Applications/Bar.app")), PathScope::Standard);
    }
}

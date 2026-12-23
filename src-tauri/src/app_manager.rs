// v4: App Manager. Installed apps with everything they keep on disk, and an
// uninstaller that shows every file first.
//
// Discovery, attribution and measuring are the ones the rest of MacBot uses
// (discovery::attribution, scanners::application_inventory). This module adds
// what an app list needs: where an app came from, duplicate copies, last use
// when macOS knows it, and the uninstall plan.
//
// The plan is a candidate list like any other. It goes through the same
// authorization pipeline, to the Trash, and into History.

use crate::discovery::attribution::{self, AppIdentity, AppIndex, Attribution};
use crate::engine::CandidateSet;
use crate::models::{AttributionConfidence, Category, RiskLevel, ScanItem};
use crate::safety::authorize::CleanupScope;
use crate::safety::protected_paths::{ProtectedPaths, Verdict};
use crate::safety::rules::ProtectionRules;
use crate::safety::tools::{self, Tool};
use crate::scanners::ScanContext;
use serde::Serialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize)]
pub struct AppEntry {
    pub name: String,
    pub bundle_id: Option<String>,
    pub version: Option<String>,
    pub path: String,
    /// "app-store" | "homebrew" | "apple" | "other"
    pub source: String,
    pub bundle_bytes: u64,
    pub support_bytes: u64,
    pub cache_bytes: u64,
    pub log_bytes: u64,
    pub container_bytes: u64,
    pub other_bytes: u64,
    pub total_bytes: u64,
    pub modified: Option<i64>,
    /// From Spotlight. None = macOS has no record, which is not the same as
    /// "never used".
    pub last_used: Option<i64>,
    pub running: bool,
    /// Other installed copies with the same bundle identifier.
    pub duplicates: Vec<String>,
    /// A copy of the same app elsewhere has a newer version.
    pub older_copy: bool,
    pub removable: bool,
    pub not_removable_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct AppList {
    pub apps: Vec<AppEntry>,
    pub shared_bytes: u64,
    pub folders: Vec<String>,
    /// False when Spotlight could not be asked at all.
    pub last_used_available: bool,
    pub homebrew_installed: bool,
}

/// `1.10.2` > `1.9`. None when either isn't plainly numeric.
pub fn newer(a: &str, b: &str) -> Option<bool> {
    let parse = |s: &str| s.split('.').map(|p| p.parse::<u64>().ok()).collect::<Option<Vec<_>>>();
    let (mut a, mut b) = (parse(a)?, parse(b)?);
    let n = a.len().max(b.len());
    a.resize(n, 0);
    b.resize(n, 0);
    Some(a > b)
}

/// bundle file name → cask token, from the links Homebrew keeps.
fn homebrew_casks(caskrooms: &[PathBuf]) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for room in caskrooms {
        let Ok(casks) = std::fs::read_dir(room) else { continue };
        for cask in casks.flatten() {
            let token = cask.file_name().to_string_lossy().into_owned();
            let Ok(versions) = std::fs::read_dir(cask.path()) else { continue };
            for v in versions.flatten() {
                let Ok(files) = std::fs::read_dir(v.path()) else { continue };
                for f in files.flatten() {
                    let n = f.file_name().to_string_lossy().into_owned();
                    if n.ends_with(".app") {
                        out.insert(n, token.clone());
                    }
                }
            }
        }
    }
    out
}

/// Ask Spotlight for every path at once. Values come back in order,
/// separated by NUL.
fn last_used(paths: &[PathBuf]) -> Option<Vec<Option<i64>>> {
    let mut out = Vec::with_capacity(paths.len());
    for chunk in paths.chunks(200) {
        let refs: Vec<&Path> = chunk.iter().map(|p| p.as_path()).collect();
        let o = tools::read(Tool::AppLastUsed, &refs).ok()?;
        let vals: Vec<Option<i64>> = o.stdout.split('\0').map(parse_mdls_date).collect();
        if vals.len() < chunk.len() {
            return None;
        }
        out.extend(vals.into_iter().take(chunk.len()));
    }
    Some(out)
}

fn parse_mdls_date(s: &str) -> Option<i64> {
    chrono::DateTime::parse_from_str(s.trim(), "%Y-%m-%d %H:%M:%S %z").ok().map(|d| d.timestamp())
}

pub fn list(ctx: &ScanContext, extra: &[PathBuf]) -> AppList {
    let home = crate::platform::home();
    let mut roots = attribution::app_roots(&home);
    roots.extend(extra.iter().filter(|p| p.is_dir()).map(|p| (p.clone(), false)));
    let cancel = ctx.cancel.clone();
    let index = AppIndex::new(attribution::discover_apps(&roots, &move || cancel.load(std::sync::atomic::Ordering::Relaxed)));
    let casks = homebrew_casks(&["/opt/homebrew/Caskroom".into(), "/usr/local/Caskroom".into()]);
    let snap = crate::safety::process::ProcessSnapshot::take();
    let used = if cfg!(target_os = "macos") { last_used(&index.apps.iter().map(|a| a.path.clone()).collect::<Vec<_>>()) } else { None };
    let mut l = build(ctx, &home, &index, &casks, used.as_deref(), &|p| snap.user_of(p).is_some());
    l.folders = roots.iter().map(|r| r.0.to_string_lossy().into_owned()).collect();
    l.homebrew_installed = tools::locate(Tool::BrewOutdated).is_some();
    l
}

fn build(
    ctx: &ScanContext,
    home: &Path,
    index: &AppIndex,
    casks: &HashMap<String, String>,
    used: Option<&[Option<i64>]>,
    running: &(dyn Fn(&Path) -> bool + Sync),
) -> AppList {
    use rayon::prelude::*;
    let size = |p: &Path| -> u64 {
        if ctx.is_cancelled() {
            return 0;
        }
        crate::safety::measure::measure_tree(p).map(|m| m.allocated.unwrap_or(m.logical)).unwrap_or(0)
    };
    // Data folders once each, then handed to their owner.
    let mut folders: Vec<(PathBuf, &str, Attribution)> = Vec::new();
    for (rel, kind) in attribution::APP_DATA_KINDS {
        for e in std::fs::read_dir(home.join(rel)).into_iter().flatten().flatten() {
            if !e.file_type().map_or(true, |t| t.is_symlink()) {
                let a = index.attribute_name(&e.file_name().to_string_lossy());
                if matches!(a, Attribution::App { .. } | Attribution::Shared { .. }) {
                    folders.push((e.path(), *kind, a));
                }
            }
        }
    }
    let sized: Vec<(u64, &str, Attribution)> = folders.into_par_iter().map(|(p, k, a)| (size(&p), k, a)).collect();
    let mut per: Vec<HashMap<&str, u64>> = vec![HashMap::new(); index.apps.len()];
    let mut shared = 0;
    for (b, k, a) in &sized {
        match a {
            Attribution::App { index: i, .. } => *per[*i].entry(k).or_default() += b,
            _ => shared += b,
        }
    }
    let apps = index
        .apps
        .par_iter()
        .enumerate()
        .map(|(i, a)| {
            let file = a.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let apple = a.system || a.bundle_id.as_deref().map_or(false, |b| b.to_lowercase().starts_with("com.apple."));
            let source = if apple {
                "apple"
            } else if a.path.join("Contents/_MASReceipt/receipt").is_file() {
                "app-store"
            } else if casks.contains_key(&file) {
                "homebrew"
            } else {
                "other"
            };
            let twins: Vec<&AppIdentity> = index.apps.iter().filter(|b| b.bundle_id.is_some() && b.bundle_id == a.bundle_id && b.path != a.path).collect();
            let g = |k: &str| per[i].get(k).copied().unwrap_or(0);
            let (support, cache, log, cont) = (g("Application Support"), g("Caches"), g("Logs"), g("Containers") + g("Group Containers"));
            let other = per[i].values().sum::<u64>() - support - cache - log - cont;
            let bundle = size(&a.path);
            let verdict = ProtectedPaths::is_allowed_app_bundle(&a.path);
            let reason = match verdict {
                Verdict::Ok => owner_problem(&a.path),
                Verdict::Blocked(r) => Some(r),
            };
            AppEntry {
                name: a.name.clone(),
                bundle_id: a.bundle_id.clone(),
                version: a.version.clone(),
                path: a.path.to_string_lossy().into_owned(),
                source: source.into(),
                bundle_bytes: bundle,
                support_bytes: support,
                cache_bytes: cache,
                log_bytes: log,
                container_bytes: cont,
                other_bytes: other,
                total_bytes: bundle + support + cache + log + cont + other,
                modified: std::fs::symlink_metadata(&a.path).ok().and_then(|m| crate::safety::measure::mtime(&m)),
                last_used: used.and_then(|u| u.get(i).copied().flatten()),
                running: running(&a.path),
                duplicates: twins.iter().map(|t| t.path.to_string_lossy().into_owned()).collect(),
                older_copy: twins.iter().any(|t| matches!((&t.version, &a.version), (Some(x), Some(y)) if newer(x, y) == Some(true))),
                removable: reason.is_none(),
                not_removable_reason: reason,
            }
        })
        .collect();
    AppList { apps, shared_bytes: shared, folders: vec![], last_used_available: used.is_some(), homebrew_installed: false }
}

#[cfg(unix)]
fn owner_problem(p: &Path) -> Option<String> {
    use std::os::unix::fs::MetadataExt;
    let md = std::fs::symlink_metadata(p).ok()?;
    (md.uid() != unsafe { libc::geteuid() }).then(|| {
        "Installed by the system or another user. Removing it needs an administrator password, which MacBot never asks for. Drag it to the Trash in Finder, or use the app's own uninstaller.".to_string()
    })
}
#[cfg(not(unix))]
fn owner_problem(_: &Path) -> Option<String> {
    None
}

// ─── Info ─────────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Default)]
pub struct Signature {
    /// "Developer ID Application: Example Inc (ABCDE12345)"
    pub signed_by: Option<String>,
    pub team_id: Option<String>,
    /// Why there is no answer.
    pub unavailable: Option<String>,
}

pub fn signature(bundle: &Path) -> Signature {
    match tools::read(Tool::AppSignature, &[bundle]) {
        Ok(o) => parse_signature(&o.stderr, o.ok),
        Err(e) => Signature { unavailable: Some(e), ..Default::default() },
    }
}

fn parse_signature(text: &str, ok: bool) -> Signature {
    let field = |k: &str| text.lines().find_map(|l| l.strip_prefix(k)).map(|s| s.trim().to_string());
    if !ok {
        return Signature { unavailable: Some("This app is not signed, or its signature can't be read.".into()), ..Default::default() };
    }
    Signature { signed_by: field("Authority="), team_id: field("TeamIdentifier=").filter(|t| t != "not set"), unavailable: None }
}

/// Homebrew's own answer to "which casks have a newer version". Reads
/// Homebrew's local list; MacBot itself goes nowhere.
pub fn homebrew_outdated() -> Result<Vec<(String, String, String)>, String> {
    let o = tools::read(Tool::BrewOutdated, &[])?;
    if !o.ok && o.stdout.trim().is_empty() {
        return Err(o.stderr.lines().last().unwrap_or("Homebrew reported an error.").to_string());
    }
    parse_outdated(&o.stdout)
}

fn parse_outdated(json: &str) -> Result<Vec<(String, String, String)>, String> {
    let v: serde_json::Value = serde_json::from_str(json).map_err(|_| "Homebrew's answer could not be read.".to_string())?;
    let s = |x: &serde_json::Value| match x {
        serde_json::Value::Array(a) => a.first().and_then(|y| y.as_str()).unwrap_or("").to_string(),
        other => other.as_str().unwrap_or("").to_string(),
    };
    Ok(v["casks"].as_array().map(|a| a.iter().map(|c| (s(&c["name"]), s(&c["installed_versions"]), s(&c["current_version"]))).collect()).unwrap_or_default())
}

// ─── Uninstall plan ───────────────────────────────────────────────

/// Everything that belongs to one app, each with why it is thought to.
/// Nothing is selected here; the UI preselects only the bundle.
pub fn uninstall_plan(bundle: &Path, rules: &ProtectionRules, extra: &[PathBuf]) -> Result<CandidateSet, String> {
    let home = crate::platform::home();
    let mut roots = attribution::app_roots(&home);
    roots.extend(extra.iter().map(|p| (p.clone(), false)));
    let index = AppIndex::new(attribution::discover_apps(&roots, &|| false));
    if let Verdict::Blocked(r) = ProtectedPaths::is_allowed_app_bundle(bundle) {
        return Err(r);
    }
    plan(bundle, &home, &index, rules)
}

fn plan(bundle: &Path, home: &Path, index: &AppIndex, rules: &ProtectionRules) -> Result<CandidateSet, String> {
    let bundle = std::fs::canonicalize(bundle).map_err(|_| "That app is no longer there.".to_string())?;
    let me = index.apps.iter().position(|a| std::fs::canonicalize(&a.path).map_or(false, |p| p == bundle)).ok_or("That app was not found.")?;
    let app = &index.apps[me];
    let stem = bundle.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let id = app.bundle_id.clone().filter(|i| crate::scanners::application_inventory::is_path_component(i));
    let twin = index.apps.iter().any(|b| b.bundle_id.is_some() && b.bundle_id == app.bundle_id && b.path != app.path);

    let mut items = Vec::new();
    let mut add = |p: &Path, name: String, cat: Category, risk: RiskLevel, why: String| {
        let risk = if twin && p != bundle { RiskLevel::Protected } else { risk };
        let why = if twin && p != bundle { format!("{} Another installed copy of {} uses it, so it stays.", why, app.name) } else { why };
        let mut i = ScanItem::new(p.to_string_lossy().into_owned(), 0, name, cat, risk, why, "Goes to the Trash. You can put it back from History.", Some(stem.clone()));
        i.app = Some(app.name.clone());
        i.scanner = "App Manager".into();
        items.push(i);
    };
    add(&bundle, format!("{} (application)", app.name), Category::Application, RiskLevel::Review, "The app itself.".into());

    for (rel, kind) in attribution::APP_DATA_KINDS {
        for e in std::fs::read_dir(home.join(rel)).into_iter().flatten().flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if e.file_type().map_or(true, |t| t.is_symlink()) {
                continue;
            }
            let p = e.path();
            let label = format!("{}: {}", kind, name);
            let regenerates = matches!(*kind, "Caches" | "Logs" | "Saved Application State");
            let cat = if regenerates { Category::ApplicationCache } else { Category::AppLeftover };
            match index.attribute_name(&name) {
                // By bundle identifier this may be any copy of the app; the
                // twin rule above covers that.
                Attribution::App { index: i, confidence, reason } if i == me || (twin && index.apps[i].bundle_id == app.bundle_id) => {
                    if *kind == "Group Containers" {
                        add(&p, label, cat, RiskLevel::Protected, "Shared storage that other apps or extensions may use. MacBot never removes it.".into());
                    } else if *kind == "Containers" {
                        match user_documents_in(&p) {
                            Some(0) => add(&p, label, cat, RiskLevel::Review, format!("{} Holds the app's settings and saved data.", reason)),
                            Some(n) => add(&p, label, cat, RiskLevel::Protected, format!("It holds {} file(s) in its Documents folder. Move them out first if you want it gone.", n)),
                            None => add(&p, label, cat, RiskLevel::Protected, "macOS doesn't let MacBot look inside, so it can't tell whether your documents are in it.".into()),
                        }
                    } else if confidence == AttributionConfidence::High {
                        add(&p, label, cat, RiskLevel::Review, if regenerates { reason.to_string() } else { format!("{} It can hold things you made in the app, not only settings.", reason) });
                    } else {
                        add(&p, label, cat, RiskLevel::Review, format!("{} This is a match by name, not by identifier: look before you select it.", reason));
                    }
                }
                Attribution::Shared { apps, .. } if apps.contains(&me) => {
                    let others: Vec<&str> = apps.iter().filter(|&&i| i != me).map(|&i| index.apps[i].name.as_str()).collect();
                    add(&p, label, cat, RiskLevel::Protected, format!("Shared with {}.", others.join(", ")));
                }
                _ => {}
            }
        }
    }
    if let Some(id) = &id {
        let idl = id.to_lowercase();
        // "<id>.plist" and "<id>.<anything>.plist": the dot matters, so
        // com.foo.App never matches com.foo.AppStore.
        let mine = |n: &str| {
            let n = n.to_lowercase();
            n.ends_with(".plist") && (n == format!("{}.plist", idl) || n.starts_with(&format!("{}.", idl)))
        };
        // …unless a longer identifier is itself an installed app.
        let other_app = |n: &str| {
            let n = n.to_lowercase();
            index.apps.iter().enumerate().any(|(i, a)| {
                i != me && a.bundle_id.as_deref().map_or(false, |o| {
                    let o = o.to_lowercase();
                    o.len() > idl.len() && (n == format!("{}.plist", o) || n.starts_with(&format!("{}.", o)))
                })
            })
        };
        for (rel, kind, why) in [
            ("Library/Preferences", "Preferences", "The app's settings."),
            ("Library/Preferences/ByHost", "Preferences", "The app's settings for this Mac."),
            ("Library/LaunchAgents", "Background item", "Starts part of the app in the background when you log in."),
        ] {
            for e in std::fs::read_dir(home.join(rel)).into_iter().flatten().flatten() {
                let n = e.file_name().to_string_lossy().into_owned();
                if e.file_type().map_or(false, |t| t.is_file()) && mine(&n) && !other_app(&n) {
                    add(&e.path(), format!("{}: {}", kind, n), Category::AppLeftover, RiskLevel::Review, why.into());
                }
            }
        }
        for sys in ["/Library/LaunchAgents", "/Library/LaunchDaemons", "/Library/PrivilegedHelperTools"] {
            for e in std::fs::read_dir(sys).into_iter().flatten().flatten() {
                let n = e.file_name().to_string_lossy().to_lowercase();
                if n == idl || n.starts_with(&format!("{}.", idl)) {
                    add(&e.path(), format!("System item: {}", e.file_name().to_string_lossy()), Category::AppLeftover, RiskLevel::Protected,
                        "Installed for all users. Removing it needs an administrator password, which MacBot never asks for; use the app's own uninstaller.".into());
                }
            }
        }
    }
    drop(add);
    let mut set = CandidateSet {
        session_id: uuid::Uuid::new_v4().to_string(),
        scope: CleanupScope::Uninstall { bundle: bundle.clone() },
        title: format!("Uninstall {}", app.name),
        items: crate::scanners::merge::merge(items),
    };
    crate::engine::prepare(&mut set, rules, true);
    // The app first, then what can be selected, largest first.
    let b = bundle.to_string_lossy().into_owned();
    set.items.sort_by_key(|i| (i.path != b, !i.eligible, std::cmp::Reverse(i.size)));
    Ok(set)
}

/// Files the user may have saved inside a sandbox container. The usual
/// Desktop/Documents/… entries are links to the real folders; only real
/// folders count. None = could not look.
fn user_documents_in(container: &Path) -> Option<u64> {
    let data = container.join("Data");
    match std::fs::read_dir(&data) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Some(0),
        Err(_) => return None,
        Ok(_) => {}
    }
    let mut n = 0;
    for d in ["Documents", "Desktop", "Downloads", "Pictures", "Movies", "Music"] {
        let p = data.join(d);
        if !std::fs::symlink_metadata(&p).map_or(false, |m| m.is_dir()) {
            continue;
        }
        for e in walkdir::WalkDir::new(&p).follow_links(false).max_depth(12) {
            match e {
                Ok(e) if e.file_type().is_file() && e.file_name() != ".DS_Store" => n += 1,
                Ok(_) => {}
                Err(_) => return None,
            }
        }
    }
    Some(n)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    struct Fx {
        root: PathBuf,
    }
    impl Fx {
        fn new() -> Self {
            let root = std::env::temp_dir().join(format!("mc-appm-{}", uuid::Uuid::new_v4()));
            fs::create_dir_all(root.join("home/Library")).unwrap();
            fs::create_dir_all(root.join("Applications")).unwrap();
            Fx { root: root.canonicalize().unwrap() }
        }
        fn app(&self, rel: &str, id: &str, ver: &str) -> PathBuf {
            let p = self.root.join(rel);
            fs::create_dir_all(p.join("Contents")).unwrap();
            fs::write(p.join("Contents/Info.plist"), format!("<?xml version=\"1.0\"?><plist version=\"1.0\"><dict><key>CFBundleIdentifier</key><string>{}</string><key>CFBundleShortVersionString</key><string>{}</string></dict></plist>", id, ver)).unwrap();
            p
        }
        fn put(&self, rel: &str) {
            let p = self.root.join("home").join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, b"data").unwrap();
        }
        fn index(&self) -> AppIndex {
            AppIndex::new(attribution::discover_apps(&[(self.root.join("Applications"), false), (self.root.join("home/Applications"), false)], &|| false))
        }
        fn plan(&self, b: &Path) -> HashMap<String, ScanItem> {
            plan(b, &self.root.join("home"), &self.index(), &Default::default())
                .unwrap()
                .items
                .into_iter()
                .map(|i| (Path::new(&i.path).strip_prefix(&self.root).unwrap().to_string_lossy().into_owned(), i))
                .collect()
        }
    }
    impl Drop for Fx {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    #[test]
    fn plan_attributes_by_identifier_and_keeps_shared_and_foreign_data() {
        let fx = Fx::new();
        let b = fx.app("Applications/Foo.app", "com.acme.Foo", "1.0");
        fx.app("Applications/Foo Pro.app", "com.acme.Foo.Pro", "1.0");
        for f in [
            "Library/Application Support/com.acme.Foo/db", "Library/Caches/com.acme.Foo/c", "Library/Preferences/com.acme.Foo.plist",
            "Library/Preferences/com.acme.FooBar.plist", "Library/Preferences/com.acme.Foo.Pro.plist", "Library/Group Containers/group.com.acme.Foo/x",
            "Library/Application Support/Acme/shared", "Library/LaunchAgents/com.acme.Foo.helper.plist", "Library/Application Support/com.other.Thing/x",
        ] {
            fx.put(f);
        }
        let p = fx.plan(&b);
        let risk = |k: &str| p.get(k).map(|i| i.risk);
        use RiskLevel::*;
        assert_eq!(risk("Applications/Foo.app"), Some(Review));
        assert_eq!(risk("home/Library/Application Support/com.acme.Foo"), Some(Review));
        assert_eq!(risk("home/Library/Caches/com.acme.Foo"), Some(Review));
        assert_eq!(risk("home/Library/Preferences/com.acme.Foo.plist"), Some(Review));
        assert_eq!(risk("home/Library/LaunchAgents/com.acme.Foo.helper.plist"), Some(Review));
        assert_eq!(risk("home/Library/Group Containers/group.com.acme.Foo"), Some(Protected), "group data is never removed");
        assert_eq!(risk("home/Library/Application Support/Acme"), Some(Protected), "vendor folder shared with Foo Pro");
        assert_eq!(risk("home/Library/Preferences/com.acme.FooBar.plist"), None, "another app's settings");
        assert_eq!(risk("home/Library/Preferences/com.acme.Foo.Pro.plist"), None, "belongs to Foo Pro");
        assert_eq!(risk("home/Library/Application Support/com.other.Thing"), None);
        assert!(p.values().all(|i| i.requires_app_closed.as_deref() == Some("Foo")));
    }

    #[test]
    fn data_stays_when_another_copy_is_installed() {
        let fx = Fx::new();
        let b = fx.app("Applications/Foo.app", "com.acme.Foo", "1.0");
        fx.app("home/Applications/Foo.app", "com.acme.Foo", "2.0");
        fx.put("Library/Caches/com.acme.Foo/c");
        let p = fx.plan(&b);
        assert_eq!(p["Applications/Foo.app"].risk, RiskLevel::Review);
        assert_eq!(p["home/Library/Caches/com.acme.Foo"].risk, RiskLevel::Protected);
    }

    #[test]
    fn container_with_documents_is_protected() {
        let fx = Fx::new();
        let b = fx.app("Applications/Foo.app", "com.acme.Foo", "1.0");
        fx.put("Library/Containers/com.acme.Foo/Data/Library/x");
        assert_eq!(fx.plan(&b)["home/Library/Containers/com.acme.Foo"].risk, RiskLevel::Review);
        fx.put("Library/Containers/com.acme.Foo/Data/Documents/novel.txt");
        let i = &fx.plan(&b)["home/Library/Containers/com.acme.Foo"];
        assert_eq!(i.risk, RiskLevel::Protected);
        assert!(i.explanation.contains("1 file(s)"));
    }

    #[test]
    fn list_finds_copies_and_sizes_each_folder_once() {
        let fx = Fx::new();
        let a = fx.app("Applications/Foo.app", "com.acme.Foo", "1.9");
        fx.app("home/Applications/Foo.app", "com.acme.Foo", "1.10");
        fx.put("Library/Caches/com.acme.Foo/c");
        let l = build(&ScanContext::for_tests(), &fx.root.join("home"), &fx.index(), &HashMap::from([("Foo.app".to_string(), "foo".to_string())]), None, &|_| false);
        assert_eq!(l.apps.len(), 2);
        let old = l.apps.iter().find(|x| x.path == a.to_string_lossy()).unwrap();
        assert!(old.older_copy && old.duplicates.len() == 1);
        assert_eq!(old.source, "homebrew");
        assert_eq!(l.apps.iter().filter(|x| x.cache_bytes > 0).count(), 1, "not counted for both copies");
        assert!(!l.last_used_available && old.last_used.is_none());
    }

    #[test]
    fn parsers() {
        assert_eq!(newer("1.10.0", "1.9"), Some(true));
        assert_eq!(newer("1.0", "1.0.0"), Some(false));
        assert_eq!(newer("1.0b2", "1.0"), None);
        assert_eq!(parse_mdls_date("2024-05-01 10:00:00 +0000"), Some(1714557600));
        assert_eq!(parse_mdls_date("(null)"), None);
        let s = parse_signature("Identifier=x\nAuthority=Developer ID Application: Acme (ABCDE12345)\nAuthority=Apple Root CA\nTeamIdentifier=ABCDE12345\n", true);
        assert_eq!((s.signed_by.as_deref(), s.team_id.as_deref()), (Some("Developer ID Application: Acme (ABCDE12345)"), Some("ABCDE12345")));
        assert!(parse_signature("code object is not signed at all", false).unavailable.is_some());
        let o = parse_outdated(r#"{"formulae":[],"casks":[{"name":"foo","installed_versions":["1.0"],"current_version":"2.0"}]}"#).unwrap();
        assert_eq!(o, vec![("foo".into(), "1.0".into(), "2.0".into())]);
        assert!(parse_outdated("not json").is_err());
    }
}

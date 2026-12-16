// v3.1: Application Intelligence — dynamic app discovery and attribution
// of Library folders to installed apps.
//
// No fixed app list limits discovery: every `.app` bundle in the
// application folders is read (Info.plist only, via the plist crate) and
// indexed by bundle id, name and vendor. A Library folder is attributed:
//   High    — its name is the bundle id, or bundle-id derived
//             ("<id>.helper", "group.<id>", "<TEAM>.<id>")
//   Medium  — it matches the app's display name, a verified alias, or is a
//             vendor folder with exactly one installed app from that vendor
//   Shared  — vendor folder used by several installed apps: never split
//   Apple   — com.apple.* : macOS / Apple apps
//   Remnant — reverse-DNS name, no installed app, no installed vendor
//   Unknown — anything else: shown as unattributed, never guessed
//
// Read-only. Never opens app data, only names and Info.plist.

use crate::models::{AppDataLocation, AppFootprint, AttributionConfidence, DiscoveredDir, SharedAppData};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct AppIdentity {
    pub name: String,
    pub bundle_id: Option<String>,
    pub version: Option<String>,
    pub path: PathBuf,
    pub system: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Attribution {
    App { index: usize, confidence: AttributionConfidence, reason: &'static str },
    Shared { vendor: String, apps: Vec<usize> },
    Apple,
    Remnant,
    Unknown,
}

/// Folder names that differ from the app's bundle id and name. Verified
/// layouts only; used only when that bundle id is actually installed.
const ALIASES: &[(&str, &str)] = &[
    ("code", "com.microsoft.vscode"),
    ("code - insiders", "com.microsoft.vscodeinsiders"),
    ("cursor", "com.todesktop.230313mzl4w4u92"),
    ("discord", "com.hnc.discord"),
    ("slack", "com.tinyspeck.slackmacgap"),
    ("zoom.us", "us.zoom.xos"),
    ("telegram desktop", "org.telegram.desktop"),
    ("spotify", "com.spotify.client"),
    ("steam", "com.valvesoftware.steam"),
    ("microsoft teams", "com.microsoft.teams2"),
    ("claude", "com.anthropic.claudefordesktop"),
    ("chatgpt", "com.openai.chat"),
    ("figma", "com.figma.desktop"),
    ("notion", "notion.id"),
    ("obsidian", "md.obsidian"),
    ("1password", "com.1password.1password"),
    ("whatsapp", "net.whatsapp.whatsapp"),
    ("signal", "org.whispersystems.signal-desktop"),
    ("docker", "com.docker.docker"),
];

/// Vendor folders that are generic words, never treated as one vendor.
const GENERIC_VENDORS: &[&str] = &["app", "apps", "com", "org", "net", "io", "dev", "co", "desktop", "helper", "data"];

pub struct AppIndex {
    pub apps: Vec<AppIdentity>,
    by_id: HashMap<String, usize>,
    by_name: HashMap<String, usize>,
    by_vendor: HashMap<String, Vec<usize>>,
}

fn vendor_of(bundle_id: &str) -> Option<String> {
    let parts: Vec<&str> = bundle_id.split('.').collect();
    if parts.len() >= 3 {
        let v = parts[1].to_ascii_lowercase();
        if !GENERIC_VENDORS.contains(&v.as_str()) && v.len() > 1 {
            return Some(v);
        }
    }
    None
}

/// `com.vendor.thing` style name (≥ 2 dots, simple segments).
pub fn looks_reverse_dns(s: &str) -> bool {
    let parts: Vec<&str> = s.split('.').collect();
    parts.len() >= 3
        && parts.iter().all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'))
        && parts[0].chars().all(|c| c.is_ascii_alphabetic())
        && parts[0].len() <= 6
}

fn squash(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_lowercase()
}

impl AppIndex {
    pub fn new(apps: Vec<AppIdentity>) -> Self {
        let mut by_id = HashMap::new();
        let mut by_name = HashMap::new();
        let mut by_vendor: HashMap<String, Vec<usize>> = HashMap::new();
        for (i, a) in apps.iter().enumerate() {
            if let Some(id) = &a.bundle_id {
                by_id.entry(id.to_ascii_lowercase()).or_insert(i);
                if let Some(v) = vendor_of(id) {
                    if !id.to_ascii_lowercase().starts_with("com.apple.") {
                        by_vendor.entry(v).or_default().push(i);
                    }
                }
            }
            by_name.entry(squash(&a.name)).or_insert(i);
        }
        Self { apps, by_id, by_name, by_vendor }
    }

    pub fn empty() -> Self {
        Self::new(vec![])
    }

    pub fn len(&self) -> usize {
        self.apps.len()
    }

    pub fn is_empty(&self) -> bool {
        self.apps.is_empty()
    }

    /// Attribute one Library folder name (any case).
    pub fn attribute_name(&self, folder: &str) -> Attribution {
        let f = folder.to_ascii_lowercase();
        if f.starts_with("com.apple.") || f.starts_with("group.com.apple.") || f.starts_with("apple") {
            return Attribution::Apple;
        }
        // 1. exact bundle id
        if let Some(&i) = self.by_id.get(&f) {
            return Attribution::App { index: i, confidence: AttributionConfidence::High, reason: "Folder name is the app's bundle identifier." };
        }
        // 2. bundle-id derived: group.<id>, <TEAM>.<id>, <id>.<suffix>
        let stripped = f.strip_prefix("group.").unwrap_or(&f);
        let candidates: Vec<&str> = {
            let mut v = vec![stripped];
            if let Some((team, rest)) = stripped.split_once('.') {
                if team.len() == 10 && team.chars().all(|c| c.is_ascii_alphanumeric()) {
                    v.push(rest);
                }
            }
            v
        };
        for cand in &candidates {
            if let Some(&i) = self.by_id.get(*cand) {
                return Attribution::App { index: i, confidence: AttributionConfidence::High, reason: "Folder name is derived from the app's bundle identifier." };
            }
            // longest installed id that is a prefix: "<id>.helper", "<id>.shipit"
            let mut parts: Vec<&str> = cand.split('.').collect();
            while parts.len() > 2 {
                parts.pop();
                let pre = parts.join(".");
                if let Some(&i) = self.by_id.get(&pre) {
                    return Attribution::App { index: i, confidence: AttributionConfidence::High, reason: "Folder belongs to a helper of the app (bundle identifier prefix)." };
                }
            }
        }
        // 3. verified alias
        if let Some((_, id)) = ALIASES.iter().find(|(a, _)| *a == f) {
            if let Some(&i) = self.by_id.get(*id) {
                return Attribution::App { index: i, confidence: AttributionConfidence::Medium, reason: "Known data folder name for this app." };
            }
        }
        // 4. display name
        if let Some(&i) = self.by_name.get(&squash(&f)) {
            if squash(&f).len() >= 3 {
                return Attribution::App { index: i, confidence: AttributionConfidence::Medium, reason: "Folder name matches the app's name." };
            }
        }
        // 5. vendor folder ("Google", "JetBrains") or vendor-prefixed id
        let vendor_key = if looks_reverse_dns(stripped) { vendor_of(stripped) } else { Some(squash(&f)) };
        if let Some(v) = vendor_key {
            if let Some(list) = self.by_vendor.get(&v) {
                if list.len() == 1 {
                    return Attribution::App { index: list[0], confidence: AttributionConfidence::Medium, reason: "Vendor folder; this is the only installed app from that vendor." };
                }
                return Attribution::Shared { vendor: v, apps: list.clone() };
            }
        }
        if looks_reverse_dns(stripped) {
            return Attribution::Remnant;
        }
        Attribution::Unknown
    }

    /// Within a shared vendor folder, attribute a child ("Chrome" inside
    /// "Google") to the one app whose name ends with it.
    pub fn attribute_vendor_child(&self, apps: &[usize], child: &str) -> Option<usize> {
        let c = squash(child);
        if c.len() < 3 {
            return None;
        }
        let hits: Vec<usize> = apps.iter().copied().filter(|&i| {
            let n = squash(&self.apps[i].name);
            n == c || n.ends_with(&c)
        }).collect();
        (hits.len() == 1).then(|| hits[0])
    }
}

// ─── Discovery of installed apps ──────────────────────────────────

/// Application folders for this platform. `home` is the current user's.
pub fn app_roots(home: &Path) -> Vec<(PathBuf, bool)> {
    let mut v = vec![(PathBuf::from("/Applications"), false), (home.join("Applications"), false)];
    if cfg!(target_os = "macos") {
        v.push((PathBuf::from("/System/Applications"), true));
    }
    v
}

/// Find `.app` bundles below `roots` (depth ≤ 3, symlinks not followed)
/// and read each Info.plist. Never fails; unreadable bundles are skipped.
pub fn discover_apps(roots: &[(PathBuf, bool)], cancel: &dyn Fn() -> bool) -> Vec<AppIdentity> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for (root, system) in roots {
        collect(root, 3, *system, &mut out, &mut seen, cancel);
    }
    out
}

fn collect(dir: &Path, depth: u32, system: bool, out: &mut Vec<AppIdentity>, seen: &mut HashSet<PathBuf>, cancel: &dyn Fn() -> bool) {
    if depth == 0 || cancel() {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        let Ok(ft) = e.file_type() else { continue };
        if ft.is_symlink() || !ft.is_dir() {
            continue;
        }
        let name = e.file_name().to_string_lossy().into_owned();
        if name.to_ascii_lowercase().ends_with(".app") {
            if seen.insert(p.clone()) {
                out.push(read_identity(&p, system));
            }
        } else if !name.starts_with('.') {
            collect(&p, depth - 1, system, out, seen, cancel);
        }
    }
}

pub fn read_identity(bundle: &Path, system: bool) -> AppIdentity {
    let stem = bundle.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let mut id = AppIdentity { name: stem, bundle_id: None, version: None, path: bundle.to_path_buf(), system };
    let plist_path = bundle.join("Contents").join("Info.plist");
    if let Ok(v) = plist::Value::from_file(&plist_path) {
        if let Some(d) = v.as_dictionary() {
            let s = |k: &str| d.get(k).and_then(|x| x.as_string()).map(|x| x.to_string());
            id.bundle_id = s("CFBundleIdentifier");
            id.version = s("CFBundleShortVersionString").or_else(|| s("CFBundleVersion"));
            if let Some(n) = s("CFBundleDisplayName").or_else(|| s("CFBundleName")) {
                if !n.trim().is_empty() {
                    id.name = n;
                }
            }
        }
    }
    id
}

// ─── Footprints from measured folders ─────────────────────────────

/// Library locations whose children are per-app data folders.
pub const APP_DATA_KINDS: &[(&str, &str)] = &[
    ("Library/Application Support", "Application Support"),
    ("Library/Containers", "Containers"),
    ("Library/Group Containers", "Group Containers"),
    ("Library/Caches", "Caches"),
    ("Library/Logs", "Logs"),
    ("Library/Saved Application State", "Saved Application State"),
    ("Library/HTTPStorages", "HTTPStorages"),
    ("Library/WebKit", "WebKit"),
    ("Library/Application Scripts", "Application Scripts"),
];

pub struct Footprints {
    pub apps: Vec<AppFootprint>,
    pub shared: Vec<SharedAppData>,
    pub unattributed: Vec<AppDataLocation>,
}

fn loc(d: &DiscoveredDir, kind: &str, confidence: AttributionConfidence, reason: &str) -> AppDataLocation {
    AppDataLocation {
        path: d.path.clone(),
        kind: kind.to_string(),
        allocated_bytes: d.allocated_bytes,
        logical_bytes: d.logical_bytes,
        file_count: d.file_count,
        modified: d.modified,
        confidence,
        reason: reason.to_string(),
    }
}

/// Build per-app footprints from the measured folders (display paths) and
/// the bundle sizes. `running` holds executable paths of live processes.
pub fn footprints(
    index: &AppIndex,
    home: &Path,
    dirs: &HashMap<String, DiscoveredDir>,
    running: &[PathBuf],
) -> Footprints {
    let mut fps: Vec<AppFootprint> = index
        .apps
        .iter()
        .map(|a| {
            let bundle = dirs.get(&a.path.to_string_lossy().into_owned());
            AppFootprint {
                name: a.name.clone(),
                bundle_id: a.bundle_id.clone(),
                version: a.version.clone(),
                install_path: Some(a.path.to_string_lossy().into_owned()),
                bundle_bytes: bundle.map(|d| d.allocated_bytes).unwrap_or(0),
                support_bytes: 0,
                container_bytes: 0,
                cache_bytes: 0,
                log_bytes: 0,
                other_bytes: 0,
                total_bytes: 0,
                last_modified: bundle.and_then(|d| d.modified),
                is_running: running.iter().any(|r| r.starts_with(&a.path)),
                installed: true,
                locations: vec![],
            }
        })
        .collect();
    let mut shared: HashMap<String, SharedAppData> = HashMap::new();
    let mut unattributed = Vec::new();

    for (rel, kind) in APP_DATA_KINDS {
        let base = home.join(rel);
        let base_s = base.to_string_lossy().into_owned();
        let mut children: Vec<&DiscoveredDir> = dirs
            .values()
            .filter(|d| Path::new(&d.path).parent().map(|p| p.to_string_lossy() == base_s).unwrap_or(false))
            .collect();
        children.sort_by(|a, b| a.path.cmp(&b.path));
        for d in children {
            let add = |fp: &mut AppFootprint, l: AppDataLocation| {
                match *kind {
                    "Application Support" => fp.support_bytes += l.allocated_bytes,
                    "Containers" | "Group Containers" => fp.container_bytes += l.allocated_bytes,
                    "Caches" => fp.cache_bytes += l.allocated_bytes,
                    "Logs" => fp.log_bytes += l.allocated_bytes,
                    _ => fp.other_bytes += l.allocated_bytes,
                }
                fp.last_modified = fp.last_modified.max(l.modified);
                fp.locations.push(l);
            };
            match index.attribute_name(&d.name) {
                Attribution::App { index: i, confidence, reason } => add(&mut fps[i], loc(d, kind, confidence, reason)),
                Attribution::Shared { vendor, apps } => {
                    // Try to split by measured child folders ("Google/Chrome").
                    let kids: Vec<&DiscoveredDir> = dirs
                        .values()
                        .filter(|k| Path::new(&k.path).parent().map(|p| p.to_string_lossy() == d.path).unwrap_or(false))
                        .collect();
                    let mut rest_alloc = d.allocated_bytes;
                    let mut rest_logical = d.logical_bytes;
                    for k in kids {
                        if let Some(i) = index.attribute_vendor_child(&apps, &k.name) {
                            rest_alloc = rest_alloc.saturating_sub(k.allocated_bytes);
                            rest_logical = rest_logical.saturating_sub(k.logical_bytes);
                            add(&mut fps[i], loc(k, kind, AttributionConfidence::Medium, "Sub-folder of the vendor folder named after this app."));
                        }
                    }
                    if rest_alloc > 0 {
                        let mut l = loc(d, kind, AttributionConfidence::Medium, "Shared by several apps from this vendor.");
                        l.allocated_bytes = rest_alloc;
                        l.logical_bytes = rest_logical;
                        let e = shared.entry(vendor.clone()).or_insert_with(|| SharedAppData {
                            vendor: vendor.clone(),
                            apps: apps.iter().map(|&i| index.apps[i].name.clone()).collect(),
                            locations: vec![],
                            allocated_bytes: 0,
                        });
                        e.allocated_bytes += l.allocated_bytes;
                        e.locations.push(l);
                    }
                }
                Attribution::Apple => {}
                Attribution::Remnant => unattributed.push(loc(d, kind, AttributionConfidence::Low, "No installed app uses this identifier; it may be left over from an app you removed.")),
                Attribution::Unknown => {
                    if d.allocated_bytes > 0 {
                        let mut l = loc(d, kind, AttributionConfidence::Low, "Mac Cleaner can't tell which app owns this folder.");
                        l.reason = "Unattributed: no installed app matches this folder name.".into();
                        unattributed.push(l);
                    }
                }
            }
        }
    }

    for fp in fps.iter_mut() {
        fp.total_bytes = fp.bundle_bytes + fp.support_bytes + fp.container_bytes + fp.cache_bytes + fp.log_bytes + fp.other_bytes;
        fp.locations.sort_by(|a, b| b.allocated_bytes.cmp(&a.allocated_bytes));
    }
    fps.sort_by(|a, b| b.total_bytes.cmp(&a.total_bytes).then(a.name.cmp(&b.name)));
    let mut shared: Vec<SharedAppData> = shared.into_values().collect();
    shared.sort_by(|a, b| b.allocated_bytes.cmp(&a.allocated_bytes));
    unattributed.sort_by(|a, b| b.allocated_bytes.cmp(&a.allocated_bytes));
    Footprints { apps: fps, shared, unattributed }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(name: &str, id: &str) -> AppIdentity {
        AppIdentity { name: name.into(), bundle_id: Some(id.into()), version: None, path: PathBuf::from(format!("/Applications/{}.app", name)), system: false }
    }

    fn idx() -> AppIndex {
        AppIndex::new(vec![
            app("Google Chrome", "com.google.Chrome"),
            app("Google Drive", "com.google.drivefs"),
            app("Slack", "com.tinyspeck.slackmacgap"),
            app("Visual Studio Code", "com.microsoft.VSCode"),
            app("Spotify", "com.spotify.client"),
        ])
    }

    #[test]
    fn exact_and_derived_ids_are_high_confidence() {
        let i = idx();
        assert!(matches!(i.attribute_name("com.spotify.client"), Attribution::App { confidence: AttributionConfidence::High, .. }));
        assert!(matches!(i.attribute_name("com.tinyspeck.slackmacgap.ShipIt"), Attribution::App { confidence: AttributionConfidence::High, .. }));
        assert!(matches!(i.attribute_name("group.com.tinyspeck.slackmacgap"), Attribution::App { confidence: AttributionConfidence::High, .. }));
        assert!(matches!(i.attribute_name("ABCDE12345.com.spotify.client"), Attribution::App { confidence: AttributionConfidence::High, .. }));
    }

    #[test]
    fn aliases_and_names_are_medium() {
        let i = idx();
        match i.attribute_name("Code") {
            Attribution::App { index, confidence, .. } => {
                assert_eq!(i.apps[index].name, "Visual Studio Code");
                assert_eq!(confidence, AttributionConfidence::Medium);
            }
            other => panic!("{:?}", other),
        }
        assert!(matches!(i.attribute_name("Spotify"), Attribution::App { .. }));
    }

    #[test]
    fn vendor_folder_with_several_apps_is_shared_not_split() {
        let i = idx();
        match i.attribute_name("Google") {
            Attribution::Shared { vendor, apps } => {
                assert_eq!(vendor, "google");
                assert_eq!(apps.len(), 2);
                let chrome = i.attribute_vendor_child(&apps, "Chrome").unwrap();
                assert_eq!(i.apps[chrome].name, "Google Chrome");
                assert!(i.attribute_vendor_child(&apps, "Common").is_none());
            }
            other => panic!("{:?}", other),
        }
        // A vendor-prefixed helper id is not a remnant while the vendor is installed.
        assert!(matches!(i.attribute_name("com.google.Keystone"), Attribution::Shared { .. }));
    }

    #[test]
    fn apple_remnant_unknown() {
        let i = idx();
        assert_eq!(i.attribute_name("com.apple.Safari"), Attribution::Apple);
        assert_eq!(i.attribute_name("com.oldvendor.OldApp"), Attribution::Remnant);
        assert_eq!(i.attribute_name("SomeFolder"), Attribution::Unknown);
        assert!(!looks_reverse_dns("My.Folder Name.x"));
    }

    #[test]
    fn discovers_apps_from_info_plist() {
        let root = std::env::temp_dir().join(format!("mc-apps-{}", uuid::Uuid::new_v4()));
        let contents = root.join("Utilities").join("Thing.app").join("Contents");
        std::fs::create_dir_all(&contents).unwrap();
        let mut d = plist::Dictionary::new();
        d.insert("CFBundleIdentifier".into(), "com.example.thing".into());
        d.insert("CFBundleName".into(), "The Thing".into());
        d.insert("CFBundleShortVersionString".into(), "2.1".into());
        plist::Value::Dictionary(d).to_file_xml(contents.join("Info.plist")).unwrap();
        std::fs::create_dir_all(root.join("NoPlist.app")).unwrap();

        let apps = discover_apps(&[(root.clone(), false)], &|| false);
        assert_eq!(apps.len(), 2);
        let t = apps.iter().find(|a| a.bundle_id.is_some()).unwrap();
        assert_eq!((t.name.as_str(), t.version.as_deref()), ("The Thing", Some("2.1")));
        let n = apps.iter().find(|a| a.bundle_id.is_none()).unwrap();
        assert_eq!(n.name, "NoPlist");
        std::fs::remove_dir_all(root).ok();
    }
}

// v4: Developer Center. What development tools use, and which build output
// can be recreated.
//
// A folder is build output only when its name AND the project file that
// produces it are both there (node_modules next to package.json, target
// next to Cargo.toml …). It is never offered when Git tracks anything in
// it, when it holds a repository, credentials or environment files, or when
// any of that can't be established. Age is shown, never used as proof that
// something is unused.

use crate::engine::CandidateSet;
use crate::models::{Category, RiskLevel, ScanItem};
use crate::safety::authorize::CleanupScope;
use crate::safety::git_index;
use crate::safety::rules::ProtectionRules;
use crate::safety::tools::{self, Tool};
use crate::scanners::ScanContext;
use serde::Serialize;
use std::path::{Path, PathBuf};

// ─── Project build output ─────────────────────────────────────────

struct Kind {
    dir: &'static str,
    /// Any of these next to it proves the project type ("*.x" = by
    /// extension). An entry starting with "/" must be inside the folder.
    proof: &'static [&'static str],
    what: &'static str,
    recreate: &'static str,
}

const KINDS: &[Kind] = &[
    Kind { dir: "node_modules", proof: &["package.json"], what: "Installed Node.js packages", recreate: "Your package manager's install command brings them back (needs the network, and exact versions need a lock file)." },
    Kind { dir: "target", proof: &["Cargo.toml", "pom.xml"], what: "Compiled output", recreate: "The next build recreates it." },
    Kind { dir: ".build", proof: &["Package.swift"], what: "Swift build output", recreate: "`swift build` recreates it." },
    Kind { dir: "build", proof: &["build.gradle", "build.gradle.kts", "pubspec.yaml", "CMakeLists.txt"], what: "Build output", recreate: "The next build recreates it." },
    Kind { dir: ".gradle", proof: &["build.gradle", "build.gradle.kts", "settings.gradle", "settings.gradle.kts"], what: "Gradle project cache", recreate: "Gradle recreates it." },
    Kind { dir: ".next", proof: &["package.json"], what: "Next.js build output", recreate: "`next build` recreates it." },
    Kind { dir: ".nuxt", proof: &["package.json"], what: "Nuxt build output", recreate: "The next build recreates it." },
    Kind { dir: ".svelte-kit", proof: &["package.json"], what: "SvelteKit build output", recreate: "The next build recreates it." },
    Kind { dir: ".angular", proof: &["angular.json"], what: "Angular build cache", recreate: "The next build recreates it." },
    Kind { dir: ".turbo", proof: &["package.json"], what: "Turborepo cache", recreate: "The next build recreates it." },
    Kind { dir: ".parcel-cache", proof: &["package.json"], what: "Parcel cache", recreate: "The next build recreates it." },
    Kind { dir: "dist", proof: &["package.json", "pyproject.toml", "setup.py"], what: "Packaged output", recreate: "Your build command recreates it. Check that no release file exists only here." },
    Kind { dir: "Pods", proof: &["Podfile"], what: "Installed CocoaPods", recreate: "`pod install` brings them back." },
    Kind { dir: ".venv", proof: &["/pyvenv.cfg"], what: "Python virtual environment", recreate: "Create it again and reinstall from your requirements. Packages installed by hand are not listed anywhere else." },
    Kind { dir: "venv", proof: &["/pyvenv.cfg"], what: "Python virtual environment", recreate: "Create it again and reinstall from your requirements. Packages installed by hand are not listed anywhere else." },
    Kind { dir: ".tox", proof: &["tox.ini", "pyproject.toml", "setup.cfg"], what: "tox test environments", recreate: "tox recreates them." },
    Kind { dir: ".pytest_cache", proof: &["/CACHEDIR.TAG"], what: "pytest cache", recreate: "pytest recreates it." },
    Kind { dir: ".mypy_cache", proof: &["/CACHEDIR.TAG"], what: "mypy cache", recreate: "mypy recreates it." },
    Kind { dir: ".ruff_cache", proof: &["/CACHEDIR.TAG"], what: "Ruff cache", recreate: "Ruff recreates it." },
    Kind { dir: "playwright-report", proof: &["playwright.config.ts", "playwright.config.js", "playwright.config.mjs"], what: "Playwright test report", recreate: "The next test run writes a new one." },
    Kind { dir: "test-results", proof: &["playwright.config.ts", "playwright.config.js", "playwright.config.mjs"], what: "Playwright test results", recreate: "The next test run writes new ones." },
    Kind { dir: "DerivedData", proof: &["*.xcodeproj", "*.xcworkspace"], what: "Xcode build output", recreate: "Xcode recreates it." },
];

const DEFAULT_ROOTS: &[&str] = &["Projects", "projects", "Developer", "dev", "Dev", "code", "Code", "src", "work", "Work", "workspace", "Workspace", "GitHub", "github", "git", "repos", "Repos", "Sites", "go/src", "IdeaProjects", "StudioProjects", "AndroidStudioProjects", "XcodeProjects", "PycharmProjects", "WebstormProjects"];
const MAX_DEPTH: usize = 7;
const MIN: u64 = 1024 * 1024;

fn proven(dir: &Path, k: &Kind) -> bool {
    let Some(parent) = dir.parent() else { return false };
    k.proof.iter().any(|p| {
        if let Some(inside) = p.strip_prefix('/') {
            return dir.join(inside).is_file();
        }
        if let Some(ext) = p.strip_prefix("*.") {
            return std::fs::read_dir(parent).map_or(false, |rd| rd.flatten().any(|e| e.path().extension().map_or(false, |x| x == ext)));
        }
        parent.join(p).is_file()
    })
}

/// Why this folder must stay, if something in it is not build output.
fn keeps(dir: &Path, name: &str) -> Option<String> {
    match git_index::tracks(dir) {
        Some(false) => {}
        Some(true) => return Some("Git tracks files in this folder, so it is part of your source.".into()),
        None => return Some("MacBot could not tell whether Git tracks files here.".into()),
    }
    // Packages ship their own keys and settings for tests; in installed
    // dependencies only a repository is a warning sign.
    let deps = matches!(name, "node_modules" | ".venv" | "venv" | "Pods" | ".tox");
    let mut seen = 0u64;
    for e in walkdir::WalkDir::new(dir).follow_links(false).same_file_system(true).min_depth(1) {
        let Ok(e) = e else { return Some("Part of it can't be read, so it can't be checked.".into()) };
        seen += 1;
        if seen > 2_000_000 {
            return Some("Too large to check completely.".into());
        }
        let n = e.file_name().to_string_lossy().to_lowercase();
        if n == ".git" {
            return Some("It contains a Git repository.".into());
        }
        if deps || !e.file_type().is_file() {
            continue;
        }
        let secret = (n == ".env" || n.starts_with(".env.")) && !n.ends_with(".example") && !n.ends_with(".sample") && !n.ends_with(".template")
            || ["id_rsa", "id_ed25519", "id_ecdsa", "credentials.json", "service-account.json", ".npmrc", ".netrc"].contains(&n.as_str())
            || [".pem", ".p12", ".pfx", ".keystore", ".jks", ".mobileprovision", "-keypair.json"].iter().any(|x| n.ends_with(x));
        if secret {
            return Some(format!("It contains \"{}\", which may be a credential or environment file.", e.file_name().to_string_lossy()));
        }
        if ["sqlite", "sqlite3", "db"].iter().any(|x| n.ends_with(&format!(".{}", x))) && !matches!(name, "target" | "DerivedData" | ".gradle" | ".turbo" | ".angular" | ".mypy_cache" | ".next") {
            return Some(format!("It contains a database, \"{}\".", e.file_name().to_string_lossy()));
        }
    }
    None
}

pub fn default_roots(home: &Path) -> Vec<PathBuf> {
    // On a case-insensitive disk "Code" and "code" are the same folder.
    let mut seen = std::collections::HashSet::new();
    DEFAULT_ROOTS.iter().map(|r| home.join(r)).filter(|p| p.is_dir()).filter(|p| seen.insert(crate::platform::trash::identity(p).map_or_else(|| p.to_string_lossy().to_lowercase(), |i| format!("{:?}", i)))).collect()
}

pub fn find_artifacts(ctx: &ScanContext, roots: &[PathBuf]) -> Vec<ScanItem> {
    use rayon::prelude::*;
    let mut hits: Vec<(PathBuf, &'static Kind)> = Vec::new();
    for root in roots {
        let mut it = walkdir::WalkDir::new(root).follow_links(false).same_file_system(true).max_depth(MAX_DEPTH).into_iter();
        while let Some(e) = it.next() {
            if ctx.is_cancelled() {
                return vec![];
            }
            let e = match e {
                Ok(e) => e,
                Err(_) => {
                    ctx.note_permission_denied();
                    continue;
                }
            };
            if !e.file_type().is_dir() || e.depth() == 0 {
                continue;
            }
            let n = e.file_name().to_string_lossy();
            if n == ".git" || n == "Library" || n.ends_with(".app") || n.ends_with(".xcodeproj") {
                it.skip_current_dir();
                continue;
            }
            if let Some(k) = KINDS.iter().find(|k| k.dir == n && proven(e.path(), k)) {
                hits.push((e.path().to_path_buf(), k));
                it.skip_current_dir(); // whole, never piece by piece
            } else if n == "node_modules" || n == ".venv" {
                it.skip_current_dir();
            }
        }
    }
    hits.sort_by(|a, b| a.0.cmp(&b.0));
    hits.dedup_by(|a, b| a.0 == b.0);
    hits.into_par_iter()
        .filter_map(|(p, k)| {
            if ctx.is_cancelled() {
                return None;
            }
            let size = ctx.measured_size(&p).ok().filter(|s| *s >= MIN)?;
            let project = p.parent().and_then(|x| x.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let (risk, why) = match keeps(&p, k.dir) {
                None => (RiskLevel::Review, format!("{} of the project \"{}\". Your source files are not in it.", k.what, project)),
                Some(r) => (RiskLevel::Protected, format!("{} of the project \"{}\". {}", k.what, project, r)),
            };
            let mut i = ScanItem::new(p.to_string_lossy().into_owned(), size, format!("{}: {}", project, k.dir), Category::BuildArtifact, risk, why, k.recreate, None);
            i.app = Some(project);
            i.scanner = "Project build output".into();
            Some(i)
        })
        .collect()
}

pub fn artifact_set(ctx: &ScanContext, roots: &[PathBuf], rules: &ProtectionRules) -> CandidateSet {
    let mut set = CandidateSet {
        session_id: uuid::Uuid::new_v4().to_string(),
        scope: CleanupScope::Standard,
        title: "Project build output".into(),
        items: crate::scanners::merge::merge(find_artifacts(ctx, roots)),
    };
    crate::engine::prepare(&mut set, rules, true);
    set.items.sort_by(|a, b| b.size.cmp(&a.size));
    set
}

// ─── Tool usage overview ──────────────────────────────────────────

#[derive(Debug, Clone, Serialize)]
pub struct ToolUsage {
    pub tool: String,
    pub bytes: u64,
    pub parts: Vec<ToolPart>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ToolPart {
    pub label: String,
    pub path: String,
    pub bytes: u64,
    /// "cache" can be cleaned from Cleanup; "installed" and "data" are for
    /// information.
    pub role: String,
    pub incomplete: bool,
}

type Row = (&'static str, &'static [(&'static str, &'static str, &'static str)]);
const USAGE: &[Row] = &[
    ("Xcode", &[("Derived data", "Library/Developer/Xcode/DerivedData", "cache"), ("Archives", "Library/Developer/Xcode/Archives", "data"), ("Device support", "Library/Developer/Xcode/iOS DeviceSupport", "cache")]),
    ("iOS simulators", &[("Devices", "Library/Developer/CoreSimulator/Devices", "data"), ("Caches", "Library/Developer/CoreSimulator/Caches", "cache")]),
    ("Docker Desktop", &[("Virtual disk", "Library/Containers/com.docker.docker/Data/vms", "data")]),
    ("Android SDK", &[("SDK", "Library/Android/sdk", "installed"), ("Emulators", ".android/avd", "data"), ("SDK", "Android/Sdk", "installed")]),
    ("Homebrew", &[("Downloads", "Library/Caches/Homebrew", "cache")]),
    ("npm", &[("Cache", ".npm", "cache")]),
    ("pnpm", &[("Store", "Library/pnpm/store", "cache"), ("Store", ".local/share/pnpm/store", "cache")]),
    ("Yarn", &[("Cache", "Library/Caches/Yarn", "cache"), ("Berry cache", ".yarn/berry/cache", "installed")]),
    ("Bun", &[("Cache", ".bun/install/cache", "cache")]),
    ("Node versions", &[("nvm", ".nvm/versions", "installed"), ("Volta", ".volta/tools", "installed")]),
    ("Python", &[("pip cache", "Library/Caches/pip", "cache"), ("pyenv versions", ".pyenv/versions", "installed"), ("Conda", "miniconda3", "installed"), ("Conda", "anaconda3", "installed")]),
    ("uv", &[("Cache", ".cache/uv", "cache"), ("Python versions", ".local/share/uv", "installed")]),
    ("Poetry", &[("Cache and environments", "Library/Caches/pypoetry", "data")]),
    ("Rust", &[("Toolchains", ".rustup/toolchains", "installed"), ("Cargo registry", ".cargo/registry", "cache"), ("Cargo Git checkouts", ".cargo/git", "cache")]),
    ("Gradle", &[("Caches", ".gradle/caches", "cache"), ("Distributions", ".gradle/wrapper", "cache")]),
    ("CocoaPods", &[("Cache", "Library/Caches/CocoaPods", "cache"), ("Spec repositories", ".cocoapods/repos", "cache")]),
    ("Go", &[("Build cache", "Library/Caches/go-build", "cache"), ("Modules", "go/pkg/mod", "cache")]),
    ("VS Code", &[("App data", "Library/Application Support/Code", "data"), ("Extensions", ".vscode/extensions", "installed")]),
    ("Cursor", &[("App data", "Library/Application Support/Cursor", "data"), ("Extensions", ".cursor/extensions", "installed")]),
    ("Windsurf", &[("App data", "Library/Application Support/Windsurf", "data"), ("Extensions", ".windsurf/extensions", "installed")]),
    ("JetBrains", &[("Indexes and caches", "Library/Caches/JetBrains", "cache"), ("Settings and plugins", "Library/Application Support/JetBrains", "data")]),
    ("Playwright", &[("Browsers", "Library/Caches/ms-playwright", "installed"), ("Browsers", ".cache/ms-playwright", "installed")]),
];

pub fn usage(ctx: &ScanContext, home: &Path) -> Vec<ToolUsage> {
    use rayon::prelude::*;
    let mut out: Vec<ToolUsage> = USAGE
        .par_iter()
        .filter_map(|(tool, parts)| {
            let parts: Vec<ToolPart> = parts
                .iter()
                .filter_map(|(label, rel, role)| {
                    if ctx.is_cancelled() {
                        return None;
                    }
                    let p = home.join(rel);
                    let m = crate::safety::measure::measure_tree(&p).ok()?;
                    let bytes = m.allocated.unwrap_or(m.logical);
                    (bytes > 0 || m.unreadable > 0).then(|| ToolPart {
                        label: label.to_string(), path: p.to_string_lossy().into_owned(), bytes, role: role.to_string(), incomplete: m.unreadable > 0,
                    })
                })
                .collect();
            (!parts.is_empty()).then(|| ToolUsage { tool: tool.to_string(), bytes: parts.iter().map(|p| p.bytes).sum(), parts })
        })
        .collect();
    out.sort_by(|a, b| b.bytes.cmp(&a.bytes));
    out
}

// ─── Docker, asked through its own CLI ────────────────────────────

#[derive(Debug, Clone, Serialize, Default)]
pub struct DockerReport {
    /// "running" | "stopped" | "not-installed" | "remote" | "error"
    pub state: String,
    pub detail: Option<String>,
    pub rows: Vec<DockerRow>,
    pub running_containers: usize,
    pub stopped_containers: usize,
    pub dangling_images: usize,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct DockerRow {
    pub kind: String,
    pub total: String,
    pub active: String,
    pub size: String,
    pub reclaimable: String,
}

pub fn docker() -> DockerReport {
    let st = |s: &str, d: Option<String>| DockerReport { state: s.into(), detail: d, ..Default::default() };
    if tools::locate(Tool::DockerSystemDf).is_none() {
        return st("not-installed", None);
    }
    if let Err(r) = docker_is_local() {
        return r;
    }
    let df = match tools::read(Tool::DockerSystemDf, &[]) {
        Ok(o) if o.ok => o.stdout,
        Ok(o) => return st("stopped", Some(o.stderr.lines().next().unwrap_or("").to_string())),
        Err(e) => return st("error", Some(e)),
    };
    let states = tools::read(Tool::DockerContainers, &[]).ok().filter(|o| o.ok).map(|o| o.stdout).unwrap_or_default();
    let dangling = tools::read(Tool::DockerDanglingImages, &[]).ok().filter(|o| o.ok).map(|o| o.stdout.lines().filter(|l| !l.trim().is_empty()).count()).unwrap_or(0);
    let running = states.lines().filter(|l| matches!(l.trim(), "running" | "paused" | "restarting")).count();
    let all = states.lines().filter(|l| !l.trim().is_empty()).count();
    DockerReport { state: "running".into(), detail: None, rows: parse_df(&df), running_containers: running, stopped_containers: all - running, dangling_images: dangling }
}

/// Only an engine on this Mac: numbers from, or commands to, a remote
/// server would be about someone else's disk.
pub fn docker_is_local() -> Result<(), DockerReport> {
    let host = tools::read(Tool::DockerContext, &[]).ok().filter(|o| o.ok).map(|o| o.stdout.trim().to_string()).unwrap_or_default();
    if host.starts_with("unix://") || host.starts_with("npipe://") {
        Ok(())
    } else if host.is_empty() {
        Err(DockerReport { state: "error".into(), detail: Some("Docker didn't say which engine it uses.".into()), ..Default::default() })
    } else {
        Err(DockerReport { state: "remote".into(), detail: Some("Docker is set to an engine on another machine. MacBot only looks at this one.".into()), ..Default::default() })
    }
}

fn parse_df(text: &str) -> Vec<DockerRow> {
    text.lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .map(|v| {
            let s = |k: &str| v[k].as_str().map(String::from).unwrap_or_else(|| if v[k].is_null() { String::new() } else { v[k].to_string() });
            DockerRow { kind: s("Type"), total: s("TotalCount"), active: s("Active"), size: s("Size"), reclaimable: s("Reclaimable") }
        })
        .collect()
}

// ─── Simulators ───────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Default)]
pub struct SimulatorReport {
    pub available: bool,
    pub detail: Option<String>,
    pub devices: Vec<Simulator>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Simulator {
    pub name: String,
    pub runtime: String,
    pub state: String,
    /// Its runtime is no longer installed: it can't be started.
    pub unusable: bool,
    pub bytes: u64,
    pub last_booted: Option<String>,
}

pub fn simulators(home: &Path) -> SimulatorReport {
    // Without this folder there are no simulators, and `xcrun` would offer
    // to install the developer tools.
    let dir = home.join("Library/Developer/CoreSimulator/Devices");
    if !dir.is_dir() {
        return SimulatorReport { detail: Some("No simulators on this Mac.".into()), ..Default::default() };
    }
    match tools::read(Tool::SimctlDevices, &[]) {
        Ok(o) if o.ok => SimulatorReport { available: true, detail: None, devices: parse_simctl(&o.stdout, &dir) },
        Ok(o) => SimulatorReport { detail: Some(o.stderr.lines().next().unwrap_or("Xcode didn't answer.").to_string()), ..Default::default() },
        Err(e) => SimulatorReport { detail: Some(e), ..Default::default() },
    }
}

fn parse_simctl(json: &str, dir: &Path) -> Vec<Simulator> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(json) else { return vec![] };
    let mut out = Vec::new();
    for (rt, list) in v["devices"].as_object().into_iter().flatten() {
        let runtime = rt.rsplit('.').next().unwrap_or(rt).replacen('-', " ", 1).replace('-', ".");
        for d in list.as_array().into_iter().flatten() {
            let udid = d["udid"].as_str().unwrap_or("");
            let bytes = d["dataPathSize"].as_u64().unwrap_or_else(|| {
                if crate::scanners::application_inventory::is_path_component(udid) {
                    crate::safety::measure::measure_tree(&dir.join(udid)).map(|m| m.allocated.unwrap_or(m.logical)).unwrap_or(0)
                } else {
                    0
                }
            });
            out.push(Simulator {
                name: d["name"].as_str().unwrap_or("?").into(),
                runtime: runtime.clone(),
                state: d["state"].as_str().unwrap_or("").into(),
                unusable: d["isAvailable"].as_bool() == Some(false),
                bytes,
                last_booted: d["lastBootedAt"].as_str().map(Into::into),
            });
        }
    }
    out.sort_by(|a, b| b.bytes.cmp(&a.bytes));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn tmp() -> PathBuf {
        let d = std::env::temp_dir().join(format!("mc-dev-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&d).unwrap();
        d.canonicalize().unwrap()
    }
    fn put(root: &Path, rel: &str, bytes: usize) {
        let p = root.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, vec![1u8; bytes]).unwrap();
    }
    const MB2: usize = 2 * 1024 * 1024;

    #[test]
    fn needs_the_project_file_and_skips_everything_else() {
        let r = tmp();
        put(&r, "web/package.json", 2);
        put(&r, "web/node_modules/a/index.js", MB2);
        put(&r, "web/node_modules/a/node_modules/b/x", 10);
        put(&r, "web/src/index.js", MB2);
        put(&r, "photos/build/holiday.jpg", MB2); // no build file: not output
        put(&r, "photos/node_modules/x", MB2);
        put(&r, "rs/Cargo.toml", 2);
        put(&r, "rs/target/debug/bin", MB2);
        put(&r, "py/.venv/pyvenv.cfg", 2);
        put(&r, "py/.venv/lib/x", MB2);
        let mut n: Vec<_> = find_artifacts(&ScanContext::for_tests(), &[r.clone()]).into_iter().map(|i| {
            assert_eq!(i.risk, RiskLevel::Review, "{}", i.explanation);
            Path::new(&i.path).strip_prefix(&r).unwrap().to_string_lossy().into_owned()
        }).collect();
        n.sort();
        assert_eq!(n, ["py/.venv", "rs/target", "web/node_modules"]);
        fs::remove_dir_all(r).unwrap();
    }

    #[test]
    fn secrets_repositories_and_databases_inside_protect_the_folder() {
        for (i, bad) in ["dist/.env", "dist/certs/key.pem", "dist/lib/.git/config", "dist/app.sqlite"].iter().enumerate() {
            let r = tmp();
            put(&r, "p/package.json", 2);
            put(&r, "p/dist/out.js", MB2);
            put(&r, &format!("p/{}", bad), 5);
            let f = find_artifacts(&ScanContext::for_tests(), &[r.clone()]);
            assert_eq!((f.len(), f[0].risk), (1, RiskLevel::Protected), "case {}: {}", i, f[0].explanation);
            fs::remove_dir_all(r).unwrap();
        }
    }

    #[test]
    fn git_tracked_output_is_source() {
        let r = tmp();
        put(&r, "p/package.json", 2);
        put(&r, "p/dist/out.js", MB2);
        let git = |a: &[&str]| std::process::Command::new("git").args(a).current_dir(r.join("p")).output().map_or(false, |o| o.status.success());
        if git(&["init", "-q"]) && git(&["add", "dist/out.js"]) {
            let f = find_artifacts(&ScanContext::for_tests(), &[r.clone()]);
            assert_eq!(f[0].risk, RiskLevel::Protected);
            assert!(f[0].explanation.contains("Git tracks"));
        }
        fs::remove_dir_all(r).unwrap();
    }

    #[test]
    fn a_file_added_after_listing_stops_the_removal() {
        let r = tmp();
        put(&r, "p/Cargo.toml", 2);
        put(&r, "p/target/debug/bin", MB2);
        let set = artifact_set(&ScanContext::for_tests(), &[r.clone()], &Default::default());
        assert!(set.items[0].eligible, "{:?}", set.items[0].skip_reason);
        put(&r, "p/target/debug/new", 3);
        let auth = crate::safety::authorize::Authorizer::with_snapshot(Default::default(), CleanupScope::Standard, crate::safety::process::ProcessSnapshot::empty());
        assert!(auth.authorize(&set.items[0]).unwrap_err().contains("changed since the scan"));
        fs::remove_dir_all(r).unwrap();
    }

    #[test]
    fn docker_and_simctl_answers_are_parsed() {
        let rows = parse_df("{\"Active\":\"1\",\"Reclaimable\":\"1.2GB (80%)\",\"Size\":\"1.5GB\",\"TotalCount\":\"5\",\"Type\":\"Images\"}\nnoise\n");
        assert_eq!(rows, vec![DockerRow { kind: "Images".into(), total: "5".into(), active: "1".into(), size: "1.5GB".into(), reclaimable: "1.2GB (80%)".into() }]);
        let j = r#"{"devices":{"com.apple.CoreSimulator.SimRuntime.iOS-17-2":[{"name":"iPhone 15","udid":"A","state":"Shutdown","isAvailable":false,"dataPathSize":42}]}}"#;
        let s = parse_simctl(j, Path::new("/nope"));
        assert_eq!((s[0].runtime.as_str(), s[0].unusable, s[0].bytes), ("iOS 17.2", true, 42));
        assert!(parse_simctl("{", Path::new("/")).is_empty());
    }

    #[test]
    fn usage_reports_only_what_exists() {
        let h = tmp();
        put(&h, ".cargo/registry/cache/a.crate", 9000);
        let u = usage(&ScanContext::for_tests(), &h);
        assert_eq!((u.len(), u[0].tool.as_str(), u[0].parts.len()), (1, "Rust", 1));
        fs::remove_dir_all(h).unwrap();
    }
}

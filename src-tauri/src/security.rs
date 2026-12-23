// v4.1: Privacy & Security Center. Reads what macOS itself reports about
// its protections, and which programs start on their own. It changes
// nothing: every switch stays in System Settings. An answer that isn't
// understood is "unknown", never "on" or "off".

use crate::safety::tools::{self, Tool};
use serde::Serialize;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum State {
    On,
    Off,
    Unknown,
}

#[derive(Debug, Clone, Serialize)]
pub struct Check {
    pub id: &'static str,
    pub title: &'static str,
    pub what: &'static str,
    pub state: State,
}

/// A program macOS starts by itself, from a launchd file.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct StartupItem {
    pub path: String,
    pub label: String,
    /// The program only. Its arguments can hold passwords and are not read out.
    pub program: Option<String>,
    pub app: Option<String>,
    /// "you" | "all-users" | "system"
    pub scope: &'static str,
    /// The program's file is gone, so this entry does nothing.
    pub program_missing: bool,
    pub readable: bool,
    pub modified: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SecurityReport {
    pub supported: bool,
    pub checks: Vec<Check>,
    pub startup: Vec<StartupItem>,
    /// Folders that exist but couldn't be listed.
    pub startup_unread: Vec<String>,
}

const CHECKS: &[(&str, &str, &str, Tool)] = &[
    ("filevault", "Disk encryption (FileVault)", "Keeps your files unreadable if this Mac is lost or stolen.", Tool::FileVaultStatus),
    ("firewall", "Firewall", "Blocks incoming connections you did not allow.", Tool::FirewallStatus),
    ("gatekeeper", "App checks (Gatekeeper)", "Checks who made an app before it opens for the first time.", Tool::GatekeeperStatus),
    ("sip", "System protection (SIP)", "Stops software from changing macOS itself.", Tool::SipStatus),
    ("updates", "Automatic security updates", "Installs urgent security fixes without waiting for you.", Tool::SecurityUpdates),
];

fn parse(t: Tool, text: &str) -> State {
    let s = text.trim().to_lowercase();
    let pick = |on: bool, off: bool| match (on, off) {
        (true, false) => State::On,
        (false, true) => State::Off,
        _ => State::Unknown,
    };
    match t {
        Tool::FileVaultStatus => pick(s.contains("filevault is on"), s.contains("filevault is off")),
        // State 2 blocks every incoming connection: also on.
        Tool::FirewallStatus => pick(s.contains("state = 1") || s.contains("state = 2"), s.contains("state = 0")),
        Tool::GatekeeperStatus => pick(s.contains("assessments enabled"), s.contains("assessments disabled")),
        // A custom configuration prints "unknown" and a list; that is neither.
        Tool::SipStatus => pick(s.contains("status: enabled"), s.contains("status: disabled")),
        Tool::SecurityUpdates => pick(s == "1", s == "0"),
        _ => State::Unknown,
    }
}

pub fn report() -> SecurityReport {
    let supported = cfg!(target_os = "macos");
    let checks = if supported {
        CHECKS
            .iter()
            .map(|(id, title, what, tool)| {
                // Some of these answer on the error stream or exit with 1.
                let state = tools::read(*tool, &[]).map_or(State::Unknown, |o| match parse(*tool, &o.stdout) {
                    State::Unknown => parse(*tool, &o.stderr),
                    s => s,
                });
                Check { id, title, what, state }
            })
            .collect()
    } else {
        vec![]
    };
    let home = crate::platform::home();
    let dirs = [
        (home.join("Library/LaunchAgents"), "you"),
        (PathBuf::from("/Library/LaunchAgents"), "all-users"),
        (PathBuf::from("/Library/LaunchDaemons"), "system"),
    ];
    let (startup, startup_unread) = if supported { startup_items(&dirs) } else { (vec![], vec![]) };
    SecurityReport { supported, checks, startup, startup_unread }
}

pub fn startup_items(dirs: &[(PathBuf, &'static str)]) -> (Vec<StartupItem>, Vec<String>) {
    let (mut out, mut unread) = (Vec::new(), Vec::new());
    for (dir, scope) in dirs {
        let rd = match std::fs::read_dir(dir) {
            Ok(r) => r,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => {
                unread.push(dir.to_string_lossy().into_owned());
                continue;
            }
        };
        for p in rd.flatten().map(|e| e.path()).filter(|p| p.extension().map_or(false, |e| e == "plist")) {
            out.push(startup_item(&p, scope));
        }
    }
    out.sort_by(|a, b| b.program_missing.cmp(&a.program_missing).then(a.scope.cmp(b.scope)).then(a.label.cmp(&b.label)));
    (out, unread)
}

fn startup_item(p: &Path, scope: &'static str) -> StartupItem {
    let modified = std::fs::metadata(p).ok().and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs() as i64);
    let value = plist::Value::from_file(p).ok();
    let dict = value.as_ref().and_then(|v| v.as_dictionary());
    let text = |k: &str| dict.and_then(|d| d.get(k)).and_then(|v| v.as_string()).map(String::from);
    let program = text("Program").or_else(|| dict.and_then(|d| d.get("ProgramArguments")).and_then(|v| v.as_array()).and_then(|a| a.first()).and_then(|v| v.as_string()).map(String::from));
    // Only a clear "not found" counts: a folder we may not read is not proof.
    let program_missing = program.as_deref().map(Path::new).map_or(false, |x| x.is_absolute() && matches!(std::fs::metadata(x), Err(e) if e.kind() == std::io::ErrorKind::NotFound));
    StartupItem {
        path: p.to_string_lossy().into_owned(),
        label: text("Label").unwrap_or_else(|| p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()),
        app: crate::performance::app_of(program.as_deref().map(Path::new)),
        program,
        scope,
        program_missing,
        readable: dict.is_some(),
        modified,
    }
}

/// System Settings pages this screen may open. Nothing else is accepted.
pub fn settings_link(id: &str) -> Option<&'static str> {
    Some(match id {
        "filevault" | "gatekeeper" => "x-apple.systempreferences:com.apple.settings.PrivacySecurity.extension",
        "firewall" => "x-apple.systempreferences:com.apple.Network-Settings.extension",
        "updates" => "x-apple.systempreferences:com.apple.Software-Update-Settings.extension",
        "startup" => "x-apple.systempreferences:com.apple.LoginItems-Settings.extension",
        _ => return None,
    })
}

#[derive(Debug, Clone, Default, Serialize, PartialEq)]
pub struct DriveHealth {
    pub name: Option<String>,
    pub solid_state: Option<bool>,
    /// "verified" | "failing"; None when the drive doesn't report it.
    pub smart: Option<&'static str>,
}

/// What the startup drive says about itself (SMART), through diskutil.
pub fn drive_health() -> Option<DriveHealth> {
    if !cfg!(target_os = "macos") {
        return None;
    }
    let o = tools::read(Tool::StartupDiskInfo, &[]).ok().filter(|o| o.ok)?;
    parse_drive(o.stdout.as_bytes())
}

fn parse_drive(xml: &[u8]) -> Option<DriveHealth> {
    let v = plist::Value::from_reader(std::io::Cursor::new(xml)).ok()?;
    let d = v.as_dictionary()?;
    Some(DriveHealth {
        name: d.get("MediaName").and_then(|v| v.as_string()).map(str::trim).filter(|s| !s.is_empty()).map(String::from),
        solid_state: d.get("SolidState").and_then(|v| v.as_boolean()),
        smart: match d.get("SMARTStatus").and_then(|v| v.as_string()) {
            Some("Verified") => Some("verified"),
            Some("Failing") => Some("failing"),
            _ => None,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_are_parsed_and_the_rest_is_unknown() {
        use Tool::*;
        for (t, s, want) in [
            (FileVaultStatus, "FileVault is On.\n", State::On),
            (FileVaultStatus, "FileVault is Off.\n", State::Off),
            (FirewallStatus, "Firewall is disabled. (State = 0)", State::Off),
            (FirewallStatus, "Firewall is enabled. (State = 1)", State::On),
            (GatekeeperStatus, "assessments disabled", State::Off),
            (SipStatus, "System Integrity Protection status: enabled.", State::On),
            (SipStatus, "System Integrity Protection status: unknown (Custom Configuration).\n Filesystem Protections: disabled", State::Unknown),
            (SecurityUpdates, "1\n", State::On),
            (SecurityUpdates, "10", State::Unknown),
            (SecurityUpdates, "", State::Unknown),
            (FileVaultStatus, "Error: something", State::Unknown),
        ] {
            assert_eq!(parse(t, s), want, "{}", s);
        }
        for (id, ..) in CHECKS {
            assert!(*id == "sip" || settings_link(id).is_some());
        }
        assert!(settings_link("https://example.com").is_none());
    }

    #[test]
    fn startup_items_show_the_program_but_never_its_arguments() {
        let d = std::env::temp_dir().join(format!("mc-start-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&d).unwrap();
        let real = d.join("tool");
        std::fs::write(&real, b"x").unwrap();
        let w = |n: &str, prog: &Path| {
            std::fs::write(d.join(n), format!("<?xml version=\"1.0\"?><plist version=\"1.0\"><dict><key>Label</key><string>{}</string><key>ProgramArguments</key><array><string>{}</string><string>--token=hunter2</string></array></dict></plist>", n, prog.display())).unwrap()
        };
        w("live.plist", &real);
        w("gone.plist", &d.join("Old.app/Contents/MacOS/old"));
        std::fs::write(d.join("broken.plist"), b"nope").unwrap();
        std::fs::write(d.join("readme.txt"), b"x").unwrap();
        let (v, unread) = startup_items(&[(d.clone(), "you"), (d.join("absent"), "system")]);
        assert!(unread.is_empty() && v.len() == 3);
        assert!(v[0].label == "gone.plist" && v[0].program_missing && v[0].app.as_deref() == Some("Old"));
        assert!(!v.iter().find(|i| i.label == "live.plist").unwrap().program_missing);
        let b = v.iter().find(|i| i.label == "broken").unwrap();
        assert!(!b.readable && !b.program_missing);
        assert!(!serde_json::to_string(&v).unwrap().contains("hunter2"));
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn drive_health_reports_only_what_the_drive_says() {
        let x = |s: &str| parse_drive(format!("<?xml version=\"1.0\"?><plist version=\"1.0\"><dict>{}</dict></plist>", s).as_bytes()).unwrap();
        let ok = x("<key>SMARTStatus</key><string>Verified</string><key>SolidState</key><true/><key>MediaName</key><string>APPLE SSD</string>");
        assert_eq!(ok, DriveHealth { name: Some("APPLE SSD".into()), solid_state: Some(true), smart: Some("verified") });
        assert_eq!(x("<key>SMARTStatus</key><string>Not Supported</string>").smart, None);
        assert!(parse_drive(b"").is_none());
    }

    /// This module must stay unable to change anything.
    #[test]
    fn only_reads() {
        let src: String = include_str!("security.rs").split("#[cfg(test)]").next().unwrap().lines().filter(|l| !l.trim_start().starts_with("//")).collect();
        for w in ["mutate", "fs::write", "remove_", "fs::rename", "engine", "Command"] {
            assert!(!src.contains(w), "security.rs uses {}", w);
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_answers() {
        let r = report();
        println!("{:#?}\n{:?}", r.checks, drive_health());
        assert!(r.checks.iter().any(|c| c.state != State::Unknown), "no protection could be read");
    }
}

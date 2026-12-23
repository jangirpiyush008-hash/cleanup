// v4.1: the scheduled checks while MacBot is closed.
//
// macOS's own scheduler (launchd) starts this same program once an hour
// with `--background-checks`. It has no window, runs whatever read-only
// check is due (automation.rs), leaves the note in the app's database,
// shows a small system notice, and exits. Off until switched on; switching
// it off removes the one file it needs. If MacBot is open, the open app
// does the checks and this exits at once.

use crate::automation;
use crate::commands::DiscoveryState;
use crate::history::HistoryState;
use serde::Serialize;
use std::path::{Path, PathBuf};

pub const IDENTIFIER: &str = "dev.stackpicks.maccleanup";
pub const FLAG: &str = "--background-checks";
/// Also written out in safety/tools.rs, where every argument is fixed.
pub const LABEL: &str = "dev.stackpicks.maccleanup.checks";

pub fn file(home: &Path) -> PathBuf {
    home.join("Library/LaunchAgents").join(format!("{}.plist", LABEL))
}

#[derive(Debug, Clone, Serialize)]
pub struct Status {
    pub supported: bool,
    pub enabled: bool,
    /// Why it can't be switched on, if it can't.
    pub reason: Option<String>,
}

pub fn status(home: &Path) -> Status {
    let supported = cfg!(target_os = "macos");
    Status { supported, enabled: supported && is_ours(&file(home)), reason: supported.then(|| program(home).err()).flatten() }
}

/// The installed app's program. A copy in Downloads or on a disk image may
/// be gone tomorrow, so only an app in an Applications folder qualifies.
fn program(home: &Path) -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    installed(&exe, home).then_some(exe).ok_or_else(|| "Move the app to your Applications folder first.".into())
}

fn installed(exe: &Path, home: &Path) -> bool {
    crate::install_location::bundle_of(exe).map_or(false, |b| !crate::install_location::needs_move(&b) && (b.starts_with("/Applications") || b.starts_with(home.join("Applications"))))
}

fn is_ours(p: &Path) -> bool {
    plist::Value::from_file(p).ok().and_then(|v| v.as_dictionary().and_then(|d| d.get("Label")).and_then(|l| l.as_string()).map(|l| l == LABEL)).unwrap_or(false)
}

fn write(p: &Path, exe: &Path) -> Result<(), String> {
    use plist::Value as V;
    if std::fs::symlink_metadata(p).is_ok() && !is_ours(p) {
        return Err("A different file is already in its place, so nothing was changed.".into());
    }
    let mut d = plist::Dictionary::new();
    d.insert("Label".into(), V::from(LABEL));
    d.insert("ProgramArguments".into(), V::Array(vec![V::from(exe.to_string_lossy().into_owned()), V::from(FLAG)]));
    d.insert("StartInterval".into(), V::Integer(3600.into()));
    d.insert("ProcessType".into(), V::from("Background"));
    d.insert("LowPriorityIO".into(), V::Boolean(true));
    std::fs::create_dir_all(p.parent().ok_or("No folder.")?).map_err(|e| e.to_string())?;
    V::Dictionary(d).to_file_xml(p).map_err(|e| e.to_string())
}

/// Remove our own schedule file, and only ours.
fn remove(p: &Path) -> Result<(), String> {
    if std::fs::symlink_metadata(p).is_err() {
        return Ok(());
    }
    if !is_ours(p) {
        return Err("That file was not made by MacBot, so it stays.".into());
    }
    std::fs::remove_file(p).map_err(|e| e.to_string())
}

pub fn set(home: &Path, on: bool) -> Result<Status, String> {
    use crate::safety::tools::{self, Tool};
    if !cfg!(target_os = "macos") {
        return Err("Only on macOS.".into());
    }
    let p = file(home);
    if on {
        write(&p, &program(home)?)?;
        // Without this it would only start after the next login.
        let _ = tools::mutate(Tool::ScheduleLoad);
        if !tools::read(Tool::ScheduleStatus, &[]).map_or(false, |o| o.ok) {
            let _ = remove(&p);
            return Err("macOS didn't accept the schedule, so it is still off.".into());
        }
    } else {
        let _ = tools::mutate(Tool::ScheduleUnload);
        remove(&p)?;
    }
    Ok(status(home))
}

/// Is another copy of this program running, other than a check like this?
fn app_is_open() -> bool {
    use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};
    let Ok(me) = std::env::current_exe() else { return true };
    let mut s = System::new();
    s.refresh_processes_specifics(ProcessesToUpdate::All, ProcessRefreshKind::new().with_exe(UpdateKind::Always).with_cmd(UpdateKind::Always));
    let own = std::process::id();
    let open = s.processes().values().any(|p| p.thread_kind().is_none() && p.pid().as_u32() != own && p.exe() == Some(me.as_path()));
    open
}

/// Entry point of `--background-checks`.
pub fn run() {
    if app_is_open() {
        return;
    }
    let Some(dir) = dirs::data_dir().map(|d| d.join(IDENTIFIER)) else { return };
    // Never create a database here: no app data means nothing was switched on.
    let db = dir.join("operations.sqlite");
    if !db.is_file() {
        return;
    }
    let history = HistoryState::open(&db);
    let mut first = None;
    automation::run_due(&history, &DiscoveryState::default(), &mut |_, title, detail| {
        first.get_or_insert((title.to_string(), detail.to_string()));
    });
    if let Some((title, detail)) = first {
        notice(&title, &format!("{}\n\nOpen MacBot to see more.", detail));
    }
}

/// A small system notice. Shown by macOS itself, so it stays after we exit.
#[cfg(target_os = "macos")]
fn notice(title: &str, text: &str) {
    use std::ffi::{c_char, c_void, CString};
    type Ref = *const c_void;
    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        fn CFStringCreateWithCString(alloc: Ref, s: *const c_char, enc: u32) -> Ref;
        fn CFRelease(r: Ref);
        fn CFUserNotificationDisplayNotice(timeout: f64, flags: usize, icon: Ref, sound: Ref, localization: Ref, header: Ref, message: Ref, button: Ref) -> i32;
    }
    let make = |s: &str| CString::new(s).ok().map(|c| unsafe { CFStringCreateWithCString(std::ptr::null(), c.as_ptr(), 0x0800_0100) }).filter(|r| !r.is_null());
    let (Some(t), Some(m)) = (make(title), make(text)) else { return };
    let n = std::ptr::null();
    // 1 = a plain note. SAFETY: both strings are valid and released after.
    unsafe {
        CFUserNotificationDisplayNotice(0.0, 1, n, n, n, t, m, n);
        CFRelease(t);
        CFRelease(m);
    }
}
#[cfg(not(target_os = "macos"))]
fn notice(_: &str, _: &str) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_identifier_as_the_app() {
        let c: serde_json::Value = serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        assert_eq!(c["identifier"], IDENTIFIER);
        assert!(include_str!("safety/tools.rs").contains(&format!("~/Library/LaunchAgents/{}.plist", LABEL)));
    }

    #[test]
    fn writes_and_removes_only_its_own_file() {
        let home = std::env::temp_dir().join(format!("mc-bg-{}", uuid::Uuid::new_v4()));
        let p = file(&home);
        write(&p, Path::new("/Applications/X.app/Contents/MacOS/x")).unwrap();
        assert!(is_ours(&p));
        write(&p, Path::new("/Applications/Y.app/Contents/MacOS/y")).unwrap();
        let v = plist::Value::from_file(&p).unwrap();
        let args = v.as_dictionary().unwrap()["ProgramArguments"].as_array().unwrap();
        assert_eq!((args.len(), args[0].as_string(), args[1].as_string()), (2, Some("/Applications/Y.app/Contents/MacOS/y"), Some(FLAG)));
        remove(&p).unwrap();
        assert!(!p.exists());
        remove(&p).unwrap();
        std::fs::write(&p, b"someone else's").unwrap();
        assert!(write(&p, Path::new("/x")).is_err() && remove(&p).is_err() && p.exists());
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn only_an_installed_app_can_be_scheduled() {
        let h = Path::new("/Users/a");
        for (p, ok) in [
            ("/Applications/M.app/Contents/MacOS/m", true),
            ("/Users/a/Applications/M.app/Contents/MacOS/m", true),
            ("/Users/a/Downloads/M.app/Contents/MacOS/m", false),
            ("/Volumes/M/M.app/Contents/MacOS/m", false),
            ("/private/var/x/AppTranslocation/y/M.app/Contents/MacOS/m", false),
            ("/usr/local/bin/m", false),
        ] {
            assert_eq!(installed(Path::new(p), h), ok, "{}", p);
        }
    }
}

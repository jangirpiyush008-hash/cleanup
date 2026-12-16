//! v3.1.1: where the app is running from, and moving it to Applications.
//!
//! An app that macOS has never seen moved by Finder (quarantined, opened
//! straight from the DMG or Downloads) runs from a randomised, read-only
//! "App Translocation" mount. The updater can't replace a read-only bundle
//! (os error 30), so updates fail there. The app detects this and, when the
//! user clicks "Move to Applications", copies its own bundle into
//! /Applications (or ~/Applications when /Applications isn't writable),
//! without the quarantine flag, and reopens from there — the same thing
//! dragging it in Finder does. No administrator password, no privileges.
//! An older copy already at the destination is moved to the Trash first.

use std::path::{Path, PathBuf};

/// The `.app` bundle that contains `exe` (…/X.app/Contents/MacOS/x).
pub fn bundle_of(exe: &Path) -> Option<PathBuf> {
    exe.ancestors()
        .find(|p| p.extension().map(|e| e == "app").unwrap_or(false))
        .map(Path::to_path_buf)
}

/// True when the path is inside macOS's App Translocation mount.
pub fn is_translocated(p: &Path) -> bool {
    p.to_string_lossy().contains("/AppTranslocation/")
}

/// True when the path is inside a mounted disk image or other volume,
/// e.g. the app was opened straight from the DMG window.
pub fn is_on_volume(p: &Path) -> bool {
    p.starts_with("/Volumes/")
}

/// Running somewhere the updater can't write to.
pub fn needs_move(bundle: &Path) -> bool {
    is_translocated(bundle) || is_on_volume(bundle)
}

/// Where the bundle should go: /Applications when writable, else
/// ~/Applications.
pub fn destination(bundle: &Path, home: &Path, applications_writable: bool) -> Option<PathBuf> {
    let name = bundle.file_name()?;
    let dir = if applications_writable { PathBuf::from("/Applications") } else { home.join("Applications") };
    Some(dir.join(name))
}

#[cfg(unix)]
fn writable(dir: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let Ok(c) = std::ffi::CString::new(dir.as_os_str().as_bytes()) else { return false };
    // SAFETY: valid NUL-terminated path; access(2) only reads it.
    unsafe { libc::access(c.as_ptr(), libc::W_OK) == 0 }
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct InstallLocation {
    pub bundle_path: Option<String>,
    pub translocated: bool,
    pub on_volume: bool,
    pub needs_move: bool,
    /// Where "Move to Applications" would put it.
    pub destination: Option<String>,
}

pub fn current(home: &Path) -> InstallLocation {
    let bundle = std::env::current_exe().ok().and_then(|e| bundle_of(&e));
    let Some(b) = bundle else {
        return InstallLocation { bundle_path: None, translocated: false, on_volume: false, needs_move: false, destination: None };
    };
    #[cfg(unix)]
    let w = writable(Path::new("/Applications"));
    #[cfg(not(unix))]
    let w = false;
    InstallLocation {
        bundle_path: Some(b.to_string_lossy().into_owned()),
        translocated: is_translocated(&b),
        on_volume: is_on_volume(&b),
        needs_move: needs_move(&b),
        destination: destination(&b, home, w).map(|d| d.to_string_lossy().into_owned()),
    }
}

/// Copy the running bundle to its destination and return that path.
/// macOS only; the caller reopens the app from the returned path.
#[cfg(target_os = "macos")]
pub fn move_to_applications(home: &Path) -> Result<PathBuf, String> {
    use std::process::Command;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let src = bundle_of(&exe).ok_or("Mac Cleaner isn't running from an app bundle.")?;
    let dest = destination(&src, home, writable(Path::new("/Applications")))
        .ok_or("Couldn't work out where to put the app.")?;
    if dest == src {
        return Ok(dest);
    }
    if let Some(dir) = dest.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("Couldn't create {}: {}", dir.display(), e))?;
    }
    if dest.exists() {
        // An older or quarantined copy: Trash only, never a hard delete.
        trash::delete(&dest).map_err(|e| format!("Couldn't move the old copy at {} to the Trash: {}", dest.display(), e))?;
    }
    // ditto keeps the bundle's code signature intact; --noqtn drops the
    // quarantine flag so the copy isn't translocated again (what a Finder
    // move achieves).
    let st = Command::new("/usr/bin/ditto")
        .args(["--noqtn"])
        .arg(&src)
        .arg(&dest)
        .status()
        .map_err(|e| format!("Couldn't copy the app: {}", e))?;
    if !st.success() {
        return Err(format!("Copying the app to {} failed.", dest.display()));
    }
    // Belt and braces for older ditto builds.
    let _ = Command::new("/usr/bin/xattr").args(["-dr", "com.apple.quarantine"]).arg(&dest).status();
    Ok(dest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_bundle_of_an_executable() {
        let exe = Path::new("/private/var/folders/x/T/AppTranslocation/ABC/d/Mac Cleanup.app/Contents/MacOS/maccleanup");
        assert_eq!(bundle_of(exe).unwrap(), Path::new("/private/var/folders/x/T/AppTranslocation/ABC/d/Mac Cleanup.app"));
        assert!(bundle_of(Path::new("/usr/bin/maccleanup")).is_none());
    }

    #[test]
    fn detects_places_the_updater_cannot_write() {
        assert!(needs_move(Path::new("/private/var/folders/68/x/T/AppTranslocation/56D3/d/Mac Cleanup.app")));
        assert!(needs_move(Path::new("/Volumes/Mac Cleanup/Mac Cleanup.app")));
        assert!(!needs_move(Path::new("/Applications/Mac Cleanup.app")));
        assert!(!needs_move(Path::new("/Users/a/Applications/Mac Cleanup.app")));
    }

    #[test]
    fn destination_prefers_applications_then_home() {
        let b = Path::new("/Volumes/Mac Cleanup/Mac Cleanup.app");
        let home = Path::new("/Users/a");
        assert_eq!(destination(b, home, true).unwrap(), Path::new("/Applications/Mac Cleanup.app"));
        assert_eq!(destination(b, home, false).unwrap(), Path::new("/Users/a/Applications/Mac Cleanup.app"));
    }
}

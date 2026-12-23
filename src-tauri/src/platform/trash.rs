// v4: the one place that moves something to the Trash, and the one place
// that puts something back.
//
// macOS uses NSFileManager directly. It needs no Automation permission
// (asking Finder by AppleScript does) and it reports where the item landed,
// so History can say "it is there" because it looked, not because it hopes.
// Windows and Linux use the `trash` crate.

use std::path::{Path, PathBuf};

/// Move to Trash. `Ok(Some(path))` when the platform says where it went.
/// Never deletes permanently: if the Trash refuses, this is an error.
#[cfg(target_os = "macos")]
pub fn move_to_trash(path: &Path) -> Result<Option<PathBuf>, String> {
    use objc2_foundation::{NSFileManager, NSString, NSURL};
    let s = path.to_str().ok_or("This name can't be handed to the Trash safely.")?;
    let url = NSURL::fileURLWithPath(&NSString::from_str(s));
    let mut out = None;
    NSFileManager::defaultManager()
        .trashItemAtURL_resultingItemURL_error(&url, Some(&mut out))
        .map_err(|e| format!("macOS couldn't move it to the Trash: {}", e.localizedDescription()))?;
    Ok(out.and_then(|u| u.path()).map(|p| PathBuf::from(p.to_string())))
}

#[cfg(not(target_os = "macos"))]
pub fn move_to_trash(path: &Path) -> Result<Option<PathBuf>, String> {
    let id = identity(path);
    trash::delete(path).map_err(|e| e.to_string())?;
    Ok(id.and_then(find_in_trash))
}

/// (st_dev, st_ino): the same object keeps both across a rename.
pub fn identity(path: &Path) -> Option<(u64, u64)> {
    let fp = crate::safety::fingerprint::capture_identity(path)?;
    Some((fp.0?, fp.1?))
}

#[cfg(not(target_os = "macos"))]
fn find_in_trash(id: (u64, u64)) -> Option<PathBuf> {
    let base = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).unwrap_or_else(|| super::home().join(".local/share"));
    std::fs::read_dir(base.join("Trash/files")).ok()?.flatten().map(|e| e.path()).find(|p| identity(p) == Some(id))
}

/// Rename without ever replacing something that is already there.
pub fn put_back(from: &Path, to: &Path) -> Result<(), String> {
    if std::fs::symlink_metadata(to).is_ok() {
        return Err("Something else is already at the original location.".into());
    }
    let parent = to.parent().ok_or("The original location is not valid.")?;
    if !parent.is_dir() {
        return Err(format!("The original folder no longer exists: {}", parent.display()));
    }
    rename_exclusive(from, to).map_err(|e| format!("Couldn't put it back: {}", e))
}

#[cfg(unix)]
fn rename_exclusive(from: &Path, to: &Path) -> std::io::Result<()> {
    use std::os::unix::ffi::OsStrExt;
    let c = |p: &Path| std::ffi::CString::new(p.as_os_str().as_bytes()).map_err(|_| std::io::Error::from(std::io::ErrorKind::InvalidInput));
    let (f, t) = (c(from)?, c(to)?);
    #[cfg(target_os = "macos")]
    let rc = unsafe { libc::renamex_np(f.as_ptr(), t.as_ptr(), libc::RENAME_EXCL) as i64 };
    #[cfg(target_os = "linux")]
    let rc = unsafe { libc::syscall(libc::SYS_renameat2, libc::AT_FDCWD, f.as_ptr(), libc::AT_FDCWD, t.as_ptr(), 1u32) };
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    let rc = -1i64;
    if rc == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

#[cfg(not(unix))]
fn rename_exclusive(from: &Path, to: &Path) -> std::io::Result<()> {
    // MoveFileEx without REPLACE_EXISTING is not exposed by std; the caller
    // checked that `to` is free.
    std::fs::rename(from, to)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp() -> PathBuf {
        let d = std::env::temp_dir().join(format!("mc-trash-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn put_back_never_overwrites() {
        let d = tmp();
        std::fs::write(d.join("trashed"), b"old").unwrap();
        std::fs::write(d.join("orig"), b"new").unwrap();
        assert!(put_back(&d.join("trashed"), &d.join("orig")).is_err());
        assert_eq!(std::fs::read(d.join("orig")).unwrap(), b"new");
        assert!(put_back(&d.join("trashed"), &d.join("gone/x")).is_err());
        put_back(&d.join("trashed"), &d.join("free")).unwrap();
        assert_eq!(std::fs::read(d.join("free")).unwrap(), b"old");
        std::fs::remove_dir_all(d).unwrap();
    }

    // The real macOS Trash with a throwaway fixture: the reported location
    // must hold the same object, and it must be possible to put it back.
    #[cfg(target_os = "macos")]
    #[test]
    fn native_trash_reports_a_verified_location() {
        let d = tmp();
        let f = d.join(format!("macbot-fixture-{}.txt", uuid::Uuid::new_v4()));
        std::fs::write(&f, b"fixture").unwrap();
        let id = identity(&f).unwrap();
        let landed = move_to_trash(&f).unwrap().expect("macOS reports where it went");
        assert!(!f.exists());
        assert_eq!(identity(&landed), Some(id), "same object in the Trash");
        put_back(&landed, &f).unwrap();
        assert_eq!(std::fs::read(&f).unwrap(), b"fixture");
        std::fs::remove_dir_all(d).unwrap();
    }
}

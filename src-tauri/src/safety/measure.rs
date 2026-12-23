// v4: one measurement routine for every cleanup candidate.
//
//   logical    sum of st_size
//   allocated  sum of st_blocks × 512: what the disk really spends
//   private    macOS only: bytes APFS would give back, i.e. blocks not
//              shared with a clone (ATTR_CMNEXT_PRIVATESIZE). Asked only for
//              files ≥ 1 MiB; smaller files count as fully private.
//
// Hard links are counted once, symlinks are never followed, and the walk
// stays on the filesystem it started on. Unreadable places are counted, so
// a partial size is never presented as complete.

use std::collections::HashSet;
use std::path::Path;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Measured {
    pub logical: u64,
    pub allocated: Option<u64>,
    pub private: Option<u64>,
    pub files: u64,
    pub newest: Option<i64>,
    pub unreadable: u64,
    /// Files that have another hard link somewhere: removing this copy may
    /// free nothing.
    pub hard_linked: u64,
}

const PRIVATE_MIN: u64 = 1024 * 1024;

pub fn measure_tree(path: &Path) -> std::io::Result<Measured> {
    let md = std::fs::symlink_metadata(path)?;
    let mut m = Measured { allocated: cfg!(unix).then_some(0), private: cfg!(target_os = "macos").then_some(0), ..Default::default() };
    if md.file_type().is_symlink() {
        // The link itself; never its target.
        m.logical = md.len();
        m.newest = mtime(&md);
        return Ok(m);
    }
    let mut seen: HashSet<(u64, u64)> = HashSet::new();
    if md.is_file() {
        add(&mut m, path, &md, &mut seen);
        return Ok(m);
    }
    m.newest = mtime(&md);
    for entry in walkdir::WalkDir::new(path).follow_links(false).same_file_system(true) {
        let Ok(entry) = entry else {
            m.unreadable += 1;
            continue;
        };
        let Ok(md) = entry.metadata() else {
            m.unreadable += 1;
            continue;
        };
        if md.is_file() {
            add(&mut m, entry.path(), &md, &mut seen);
        } else {
            m.newest = m.newest.max(mtime(&md));
        }
    }
    Ok(m)
}

fn add(m: &mut Measured, path: &Path, md: &std::fs::Metadata, seen: &mut HashSet<(u64, u64)>) {
    let _ = path;
    m.newest = m.newest.max(mtime(md));
    #[cfg(not(unix))]
    let allocated = md.len();
    #[cfg(unix)]
    let allocated;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if md.nlink() > 1 {
            m.hard_linked += 1;
            if !seen.insert((md.dev(), md.ino())) {
                return;
            }
        }
        allocated = md.blocks().saturating_mul(512);
        if let Some(a) = m.allocated.as_mut() {
            *a = a.saturating_add(allocated);
        }
    }
    #[cfg(not(unix))]
    let _ = seen;
    if let Some(p) = m.private.as_mut() {
        let own = if allocated >= PRIVATE_MIN { private_size(path).unwrap_or(allocated) } else { allocated };
        *p = p.saturating_add(own.min(allocated));
    }
    m.files += 1;
    m.logical = m.logical.saturating_add(md.len());
}

pub fn mtime(md: &std::fs::Metadata) -> Option<i64> {
    md.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok().map(|d| d.as_secs() as i64)
}

/// Bytes only this file uses. A clone made by Finder or `cp -c` shares its
/// blocks, so removing one copy gives back much less than its size.
#[cfg(target_os = "macos")]
pub fn private_size(path: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    const ATTR_BIT_MAP_COUNT: u16 = 5;
    const ATTR_CMNEXT_PRIVATESIZE: u32 = 0x0000_0008;
    const FSOPT_NOFOLLOW: u32 = 0x0000_0001;
    const FSOPT_ATTR_CMN_EXTENDED: u32 = 0x0000_0020;
    #[repr(C)]
    struct AttrList {
        bitmapcount: u16,
        reserved: u16,
        commonattr: u32,
        volattr: u32,
        dirattr: u32,
        fileattr: u32,
        forkattr: u32,
    }
    let c = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut al = AttrList { bitmapcount: ATTR_BIT_MAP_COUNT, reserved: 0, commonattr: 0, volattr: 0, dirattr: 0, fileattr: 0, forkattr: ATTR_CMNEXT_PRIVATESIZE };
    // u32 length, then an 8-byte off_t, packed on a 4-byte boundary.
    let mut buf = [0u8; 32];
    let rc = unsafe {
        libc::getattrlist(
            c.as_ptr(),
            &mut al as *mut AttrList as *mut libc::c_void,
            buf.as_mut_ptr() as *mut libc::c_void,
            buf.len(),
            FSOPT_NOFOLLOW | FSOPT_ATTR_CMN_EXTENDED,
        )
    };
    let len = u32::from_ne_bytes([buf[0], buf[1], buf[2], buf[3]]) as usize;
    if rc != 0 || len < 12 {
        return None;
    }
    let v = i64::from_ne_bytes(buf[4..12].try_into().ok()?);
    u64::try_from(v).ok()
}

#[cfg(not(target_os = "macos"))]
pub fn private_size(_path: &Path) -> Option<u64> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn tmp() -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("mc-measure-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&d).unwrap();
        d.canonicalize().unwrap()
    }

    #[test]
    fn empty_folder_measures_zero_and_missing_is_an_error() {
        let d = tmp();
        let m = measure_tree(&d).unwrap();
        assert_eq!((m.logical, m.files, m.unreadable), (0, 0, 0));
        assert!(measure_tree(&d.join("nope")).is_err());
        fs::remove_dir_all(d).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn hard_links_count_once_and_symlinks_are_not_followed() {
        let d = tmp();
        fs::write(d.join("a"), vec![1u8; 100_000]).unwrap();
        fs::hard_link(d.join("a"), d.join("b")).unwrap();
        fs::create_dir(d.join("in")).unwrap();
        std::os::unix::fs::symlink(d.join("a"), d.join("in/link")).unwrap();
        let m = measure_tree(&d).unwrap();
        assert_eq!(m.logical, 100_000);
        assert_eq!(m.hard_linked, 2);
        assert_eq!(measure_tree(&d.join("in")).unwrap().logical, 0);
        fs::remove_dir_all(d).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn sparse_file_allocated_is_below_logical() {
        let d = tmp();
        fs::File::create(d.join("sparse")).unwrap().set_len(50 * 1024 * 1024).unwrap();
        let m = measure_tree(&d).unwrap();
        assert_eq!(m.logical, 50 * 1024 * 1024);
        assert!(m.allocated.unwrap() < 10 * 1024 * 1024);
        fs::remove_dir_all(d).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn unreadable_folder_is_counted_not_called_empty() {
        use std::os::unix::fs::PermissionsExt;
        if unsafe { libc::geteuid() } == 0 {
            return; // root reads everything
        }
        let d = tmp();
        let locked = d.join("locked");
        fs::create_dir(&locked).unwrap();
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
        let m = measure_tree(&d).unwrap();
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o700)).unwrap();
        assert!(m.unreadable >= 1);
        fs::remove_dir_all(d).unwrap();
    }

    // APFS: a clone shares its blocks with the original, so neither copy
    // has much private data. Runs only where the temp folder is on APFS.
    #[cfg(target_os = "macos")]
    #[test]
    fn apfs_clone_reports_shared_blocks() {
        let d = tmp();
        let (a, b) = (d.join("a.bin"), d.join("b.bin"));
        let data: Vec<u8> = (0..8 * 1024 * 1024u32).map(|i| (i.wrapping_mul(2654435761) >> 24) as u8).collect();
        fs::write(&a, &data).unwrap();
        fs::File::open(&a).unwrap().sync_all().unwrap();
        let alone = private_size(&a);
        let ok = std::process::Command::new("/bin/cp").arg("-c").arg(&a).arg(&b).status().unwrap().success();
        assert!(ok, "clone could not be made");
        let shared = private_size(&b);
        eprintln!("private size alone={:?} clone={:?}", alone, shared);
        assert!(alone.unwrap() >= 7 * 1024 * 1024, "{:?}", alone);
        assert!(shared.unwrap() < 1024 * 1024, "{:?}", shared);
        fs::remove_dir_all(d).unwrap();
    }
}

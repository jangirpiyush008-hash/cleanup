// v3.1: mounted-volume discovery and power source.
//
// macOS: getmntinfo(3) — every mounted filesystem with its type and flags,
// no shell command. Linux: /proc/self/mounts + statvfs. Pseudo filesystems
// (devfs, autofs, proc, …) are left out. Sizes are what the OS reports for
// each volume; APFS volumes share one container, so their "available" is
// the container's free space.

use crate::models::VolumeInfo;
use std::path::Path;

const PSEUDO_FS: &[&str] = &[
    "devfs", "autofs", "proc", "sysfs", "devpts", "cgroup", "cgroup2", "securityfs", "debugfs",
    "tracefs", "mqueue", "pstore", "bpf", "configfs", "fusectl", "hugetlbfs", "binfmt_misc",
    "nullfs", "nsfs", "ramfs", "rpc_pipefs", "selinuxfs", "efivarfs", "squashfs",
];
const NETWORK_FS: &[&str] = &["smbfs", "afpfs", "nfs", "nfs4", "webdav", "cifs", "sshfs", "fuse.sshfs", "9p"];

fn name_for(mount: &str) -> String {
    if mount == "/" {
        return "Macintosh HD".into();
    }
    Path::new(mount)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| mount.to_string())
}

pub fn is_external_mount_point(mount: &str) -> bool {
    let p = Path::new(mount);
    ["/Volumes", "/media", "/mnt", "/run/media"]
        .iter()
        .any(|m| p.starts_with(m) && p.components().count() > Path::new(m).components().count())
}

#[cfg(target_os = "macos")]
pub fn list_volumes() -> Vec<VolumeInfo> {
    use std::ffi::CStr;
    let mut buf: *mut libc::statfs = std::ptr::null_mut();
    // MNT_NOWAIT: use cached stats; never blocks on a sleeping network share.
    let n = unsafe { libc::getmntinfo(&mut buf, libc::MNT_NOWAIT) };
    if n <= 0 || buf.is_null() {
        return vec![];
    }
    let mounts = unsafe { std::slice::from_raw_parts(buf, n as usize) };
    let mut out = Vec::new();
    for m in mounts {
        let cs = |a: &[libc::c_char]| unsafe { CStr::from_ptr(a.as_ptr()) }.to_string_lossy().into_owned();
        let fs = cs(&m.f_fstypename);
        let mount = cs(&m.f_mntonname);
        let device = cs(&m.f_mntfromname);
        if PSEUDO_FS.contains(&fs.as_str()) {
            continue;
        }
        let flags = m.f_flags as i64;
        let dont_browse = flags & (libc::MNT_DONTBROWSE as i64) != 0;
        let is_data = mount == "/System/Volumes/Data";
        // Hidden system helper volumes (VM, Preboot, Update, xarts …) are
        // not user storage; keep "/" and the data volume.
        if dont_browse && mount != "/" && !is_data {
            continue;
        }
        let bsize = m.f_bsize as u64;
        let total = m.f_blocks.saturating_mul(bsize);
        let avail = m.f_bavail.saturating_mul(bsize);
        let used = m.f_blocks.saturating_sub(m.f_bfree).saturating_mul(bsize);
        out.push(VolumeInfo {
            name: if is_data { "Macintosh HD — Data".into() } else { name_for(&mount) },
            is_root: mount == "/",
            is_data_volume: is_data,
            is_read_only: flags & (libc::MNT_RDONLY as i64) != 0,
            is_local: flags & (libc::MNT_LOCAL as i64) != 0,
            is_network: NETWORK_FS.contains(&fs.as_str()),
            is_external: is_external_mount_point(&mount),
            mount_point: mount,
            filesystem: fs,
            device,
            total_bytes: total,
            available_bytes: avail,
            used_bytes: used,
            walked: false,
        });
    }
    out
}

#[cfg(all(unix, not(target_os = "macos")))]
pub fn list_volumes() -> Vec<VolumeInfo> {
    let text = std::fs::read_to_string("/proc/self/mounts").unwrap_or_default();
    let mut out: Vec<VolumeInfo> = Vec::new();
    for line in text.lines() {
        let f: Vec<&str> = line.split_whitespace().collect();
        if f.len() < 4 {
            continue;
        }
        let (device, mount, fs, opts) = (f[0], unescape(f[1]), f[2], f[3]);
        if PSEUDO_FS.contains(&fs) || fs == "tmpfs" && mount != "/tmp" {
            continue;
        }
        if out.iter().any(|v| v.mount_point == mount) {
            continue;
        }
        let Some((total, avail, used)) = statvfs(&mount) else { continue };
        if total == 0 {
            continue;
        }
        out.push(VolumeInfo {
            name: name_for(&mount),
            is_root: mount == "/",
            is_data_volume: mount == "/",
            is_read_only: opts.split(',').any(|o| o == "ro"),
            is_local: !NETWORK_FS.contains(&fs),
            is_network: NETWORK_FS.contains(&fs),
            is_external: is_external_mount_point(&mount),
            mount_point: mount,
            filesystem: fs.to_string(),
            device: device.to_string(),
            total_bytes: total,
            available_bytes: avail,
            used_bytes: used,
            walked: false,
        });
    }
    out
}

#[cfg(all(unix, not(target_os = "macos")))]
fn unescape(s: &str) -> String {
    s.replace("\\040", " ").replace("\\011", "\t").replace("\\134", "\\")
}

#[cfg(unix)]
pub fn statvfs(path: &str) -> Option<(u64, u64, u64)> {
    use std::ffi::CString;
    let c = CString::new(path).ok()?;
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(c.as_ptr(), &mut st) } != 0 {
        return None;
    }
    let fr = st.f_frsize as u64;
    let total = (st.f_blocks as u64).saturating_mul(fr);
    let avail = (st.f_bavail as u64).saturating_mul(fr);
    let used = (st.f_blocks as u64).saturating_sub(st.f_bfree as u64).saturating_mul(fr);
    Some((total, avail, used))
}

#[cfg(not(unix))]
pub fn list_volumes() -> Vec<VolumeInfo> {
    vec![]
}

// ─── Power source (battery-aware scanning) ────────────────────────

/// `Some(true)` on battery, `Some(false)` on AC, `None` if unknown.
#[cfg(target_os = "macos")]
pub fn on_battery() -> Option<bool> {
    use std::ffi::{c_char, c_void, CStr};
    #[link(name = "IOKit", kind = "framework")]
    extern "C" {
        fn IOPSCopyPowerSourcesInfo() -> *const c_void;
        fn IOPSGetProvidingPowerSourceType(snapshot: *const c_void) -> *const c_void;
    }
    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        fn CFRelease(cf: *const c_void);
        fn CFStringGetCString(s: *const c_void, buf: *mut c_char, size: isize, encoding: u32) -> u8;
    }
    const UTF8: u32 = 0x0800_0100;
    unsafe {
        let snap = IOPSCopyPowerSourcesInfo();
        if snap.is_null() {
            return None;
        }
        // "Get" rule: the type string is owned by the snapshot.
        let ty = IOPSGetProvidingPowerSourceType(snap);
        let mut buf = [0 as c_char; 64];
        let ok = !ty.is_null() && CFStringGetCString(ty, buf.as_mut_ptr(), buf.len() as isize, UTF8) != 0;
        let s = if ok { Some(CStr::from_ptr(buf.as_ptr()).to_string_lossy().into_owned()) } else { None };
        CFRelease(snap);
        s.map(|t| t == "Battery Power")
    }
}

#[cfg(target_os = "linux")]
pub fn on_battery() -> Option<bool> {
    let rd = std::fs::read_dir("/sys/class/power_supply").ok()?;
    let mut saw_mains = false;
    for e in rd.flatten() {
        let p = e.path();
        let ty = std::fs::read_to_string(p.join("type")).unwrap_or_default();
        if ty.trim() == "Mains" {
            saw_mains = true;
            if std::fs::read_to_string(p.join("online")).unwrap_or_default().trim() == "1" {
                return Some(false);
            }
        }
    }
    saw_mains.then_some(true)
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub fn on_battery() -> Option<bool> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn external_mount_points() {
        assert!(is_external_mount_point("/Volumes/Backup"));
        assert!(!is_external_mount_point("/Volumes"));
        assert!(is_external_mount_point("/media/usb"));
        assert!(!is_external_mount_point("/"));
        assert!(!is_external_mount_point("/System/Volumes/Data"));
    }

    #[cfg(unix)]
    #[test]
    fn lists_at_least_the_root_volume() {
        let v = list_volumes();
        assert!(!v.is_empty(), "no volumes listed");
        assert!(v.iter().all(|x| x.total_bytes > 0));
    }
}

// v4: is anything using this path right now?
//
// A snapshot of running programs (name, executable, working folder) and of
// the files they hold open. Read-only; nothing is ever signalled or closed.
// Only processes this user may inspect are visible, so "not in use" means
// "no use found", and the other checks still apply.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

#[derive(Debug, Clone)]
pub struct ProcInfo {
    pub pid: u32,
    pub name: String,
    pub exe: Option<PathBuf>,
    pub cwd: Option<PathBuf>,
}

#[derive(Debug, Clone)]
pub struct ProcessSnapshot {
    pub procs: Vec<ProcInfo>,
    /// (path, index into procs)
    pub open_files: Vec<(PathBuf, usize)>,
    pub taken: Instant,
}

/// Re-read the process list when it is older than this.
pub const MAX_AGE: Duration = Duration::from_secs(3);

impl ProcessSnapshot {
    pub fn take() -> Self {
        let mut sys = System::new();
        sys.refresh_processes_specifics(
            ProcessesToUpdate::All,
            ProcessRefreshKind::new().with_exe(UpdateKind::Always).with_cwd(UpdateKind::Always),
        );
        let me = std::process::id();
        let mut procs = Vec::new();
        for (pid, p) in sys.processes() {
            if pid.as_u32() == me {
                continue;
            }
            procs.push(ProcInfo {
                pid: pid.as_u32(),
                name: p.name().to_string_lossy().into_owned(),
                exe: p.exe().map(|e| e.to_path_buf()),
                cwd: p.cwd().map(|e| e.to_path_buf()),
            });
        }
        let mut open_files = Vec::new();
        for (i, p) in procs.iter().enumerate() {
            for f in open_files_of(p.pid) {
                open_files.push((f, i));
            }
        }
        Self { procs, open_files, taken: Instant::now() }
    }

    pub fn empty() -> Self {
        Self { procs: vec![], open_files: vec![], taken: Instant::now() }
    }

    pub fn is_stale(&self) -> bool {
        self.taken.elapsed() > MAX_AGE
    }

    /// Is the named app running? Matches the process name exactly, or an
    /// executable inside `<name>.app`. No loose substring matching.
    pub fn app_running(&self, name: &str) -> Option<&ProcInfo> {
        let n = name.trim().to_lowercase();
        if n.is_empty() {
            return None;
        }
        let bundle = format!("/{}.app/", n);
        self.procs.iter().find(|p| {
            p.name.to_lowercase() == n
                || p.exe.as_ref().map_or(false, |e| e.to_string_lossy().to_lowercase().contains(&bundle))
        })
    }

    /// First program found using `path` or anything below it.
    pub fn user_of(&self, path: &Path) -> Option<(&ProcInfo, &'static str)> {
        for p in &self.procs {
            if p.exe.as_ref().map_or(false, |e| e.starts_with(path)) {
                return Some((p, "is running from here"));
            }
            if p.cwd.as_ref().map_or(false, |e| e.starts_with(path)) {
                return Some((p, "is working in this folder"));
            }
        }
        self.open_files
            .iter()
            .find(|(f, _)| f.starts_with(path))
            .map(|(_, i)| (&self.procs[*i], "has a file open here"))
    }
}

#[cfg(target_os = "linux")]
fn open_files_of(pid: u32) -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(format!("/proc/{}/fd", pid)) else { return vec![] };
    rd.flatten()
        .filter_map(|e| std::fs::read_link(e.path()).ok())
        .filter(|p| p.is_absolute() && !p.starts_with("/dev") && !p.starts_with("/proc"))
        .collect()
}

/// proc_pidinfo(PROC_PIDLISTFDS), then the path of every vnode descriptor.
#[cfg(target_os = "macos")]
fn open_files_of(pid: u32) -> Vec<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    const PROC_PIDLISTFDS: i32 = 1;
    const PROC_PIDFDVNODEPATHINFO: i32 = 2;
    const PROX_FDTYPE_VNODE: u32 = 1;
    // struct vnode_fdinfowithpath: proc_fileinfo (24) + vnode_info (152) +
    // char[MAXPATHLEN]. Verified by the macOS test below.
    const INFO_SIZE: usize = 1200;
    const PATH_OFFSET: usize = 176;
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct FdInfo {
        fd: i32,
        kind: u32,
    }
    extern "C" {
        fn proc_pidinfo(pid: i32, flavor: i32, arg: u64, buffer: *mut libc::c_void, size: i32) -> i32;
        fn proc_pidfdinfo(pid: i32, fd: i32, flavor: i32, buffer: *mut libc::c_void, size: i32) -> i32;
    }
    let pid = pid as i32;
    let need = unsafe { proc_pidinfo(pid, PROC_PIDLISTFDS, 0, std::ptr::null_mut(), 0) };
    if need <= 0 {
        return vec![];
    }
    let each = std::mem::size_of::<FdInfo>();
    let mut fds = vec![FdInfo { fd: 0, kind: 0 }; need as usize / each + 16];
    let got = unsafe { proc_pidinfo(pid, PROC_PIDLISTFDS, 0, fds.as_mut_ptr() as *mut libc::c_void, (fds.len() * each) as i32) };
    if got <= 0 {
        return vec![];
    }
    fds.truncate(got as usize / each);
    let mut out = Vec::new();
    for f in fds.iter().filter(|f| f.kind == PROX_FDTYPE_VNODE) {
        let mut buf = [0u8; INFO_SIZE];
        let n = unsafe { proc_pidfdinfo(pid, f.fd, PROC_PIDFDVNODEPATHINFO, buf.as_mut_ptr() as *mut libc::c_void, INFO_SIZE as i32) };
        if n as usize != INFO_SIZE {
            continue;
        }
        let path = &buf[PATH_OFFSET..];
        let len = path.iter().position(|b| *b == 0).unwrap_or(0);
        if len > 1 && path[0] == b'/' {
            out.push(PathBuf::from(std::ffi::OsStr::from_bytes(&path[..len])));
        }
    }
    out
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn open_files_of(_pid: u32) -> Vec<PathBuf> {
    vec![] // Windows itself refuses to move a file another program has open.
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snap(procs: Vec<ProcInfo>, open: Vec<(PathBuf, usize)>) -> ProcessSnapshot {
        ProcessSnapshot { procs, open_files: open, taken: Instant::now() }
    }
    fn p(name: &str, exe: Option<&str>, cwd: Option<&str>) -> ProcInfo {
        ProcInfo { pid: 1, name: name.into(), exe: exe.map(Into::into), cwd: cwd.map(Into::into) }
    }

    #[test]
    fn app_match_is_exact_or_by_bundle() {
        let s = snap(vec![p("Google Chrome Helper", Some("/Applications/Google Chrome.app/Contents/MacOS/x"), None), p("dockerd", None, None)], vec![]);
        assert!(s.app_running("google chrome").is_some());
        assert!(s.app_running("Docker").is_none(), "no substring guessing");
        assert!(s.app_running("").is_none());
    }

    #[test]
    fn finds_use_by_exe_cwd_and_open_file() {
        let s = snap(
            vec![p("a", Some("/x/bin/a"), None), p("b", None, Some("/proj/target/debug")), p("c", None, None)],
            vec![(PathBuf::from("/cache/db.sqlite"), 2)],
        );
        assert_eq!(s.user_of(Path::new("/x")).unwrap().0.name, "a");
        assert_eq!(s.user_of(Path::new("/proj/target")).unwrap().0.name, "b");
        assert_eq!(s.user_of(Path::new("/cache")).unwrap().0.name, "c");
        assert!(s.user_of(Path::new("/cach")).is_none(), "path components, not string prefixes");
    }

    // A real child process holding a real file open is found.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn sees_a_file_held_open_by_another_process() {
        let d = std::env::temp_dir().join(format!("mc-proc-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&d).unwrap();
        let d = d.canonicalize().unwrap();
        let f = d.join("held.txt");
        std::fs::write(&f, b"x").unwrap();
        let mut child = std::process::Command::new("/bin/sleep")
            .arg("30")
            .stdin(std::fs::File::open(&f).unwrap())
            .spawn()
            .unwrap();
        std::thread::sleep(Duration::from_millis(200));
        let s = ProcessSnapshot::take();
        let hit = s.user_of(&d).map(|(p, why)| (p.pid, why));
        child.kill().unwrap();
        child.wait().unwrap();
        assert_eq!(hit, Some((child.id(), "has a file open here")));
        std::fs::remove_dir_all(d).unwrap();
    }
}

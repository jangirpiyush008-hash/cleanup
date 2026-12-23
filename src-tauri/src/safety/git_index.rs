// v4: does Git track anything in this folder?
//
// Reads .git/index directly (versions 2 and 3). Starting `git` instead
// would pop up Apple's "install developer tools" dialog on Macs without
// it. Version 4 and split indexes are reported as unknown, and unknown
// means the folder is left alone.

use std::path::{Path, PathBuf};

/// The repository a path belongs to: (work tree, git dir).
pub fn repo_of(path: &Path) -> Option<(PathBuf, PathBuf)> {
    for dir in path.ancestors() {
        let g = dir.join(".git");
        let Ok(md) = std::fs::symlink_metadata(&g) else { continue };
        if md.is_dir() {
            return Some((dir.to_path_buf(), g));
        }
        if md.is_file() {
            // Worktree or submodule: "gitdir: <path>"
            let t = std::fs::read_to_string(&g).ok()?;
            let target = Path::new(t.strip_prefix("gitdir:")?.trim());
            let target = if target.is_absolute() { target.to_path_buf() } else { dir.join(target) };
            return Some((dir.to_path_buf(), target));
        }
    }
    None
}

/// Some(true) tracked, Some(false) not tracked (or no repository),
/// None unknown.
pub fn tracks(path: &Path) -> Option<bool> {
    let Some((work, git)) = repo_of(path.parent()?) else { return Some(false) };
    let rel = path.strip_prefix(&work).ok()?.to_str()?.replace('\\', "/");
    let data = match std::fs::read(git.join("index")) {
        Ok(d) => d,
        // A repository with nothing added yet has no index.
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Some(false),
        Err(_) => return None,
    };
    has_entry(&data, rel.as_bytes())
}

fn has_entry(d: &[u8], rel: &[u8]) -> Option<bool> {
    let u32_at = |o: usize| d.get(o..o + 4).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]));
    if d.get(..4)? != b"DIRC" {
        return None;
    }
    let version = u32_at(4)?;
    if !(2..=3).contains(&version) {
        return None;
    }
    let count = u32_at(8)?;
    let mut o = 12;
    for _ in 0..count {
        let flags = u16::from_be_bytes([*d.get(o + 60)?, *d.get(o + 61)?]);
        let extended = version >= 3 && flags & 0x4000 != 0;
        let start = o + 62 + if extended { 2 } else { 0 };
        let len = d.get(start..)?.iter().position(|b| *b == 0)?;
        let name = &d[start..start + len];
        if name == rel || (name.len() > rel.len() && name.starts_with(rel) && name[rel.len()] == b'/') {
            return Some(true);
        }
        // Entries are NUL-padded to a multiple of eight, with at least one.
        o += ((start - o) + len + 8) / 8 * 8;
    }
    // A split index ("link" extension) keeps entries in another file.
    if d.get(o..o + 4) == Some(b"link") {
        return None;
    }
    Some(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::process::Command;

    fn git(d: &Path, a: &[&str]) -> bool {
        Command::new("git").args(["-c", "user.name=t", "-c", "user.email=t@example.invalid", "-c", "init.defaultBranch=main"]).args(a).current_dir(d).output().map_or(false, |o| o.status.success())
    }

    #[test]
    fn reads_a_real_index() {
        let d = std::env::temp_dir().join(format!("mc-git-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(d.join("dist")).unwrap();
        fs::create_dir_all(d.join("build")).unwrap();
        let d = d.canonicalize().unwrap();
        for f in ["dist/a.js", "build/b.o", "main.c", "distribution.txt"] {
            fs::write(d.join(f), f).unwrap();
        }
        assert_eq!(tracks(&d.join("dist")), Some(false), "no repository");
        if !git(&d, &["init", "-q"]) {
            return; // no git on this machine
        }
        assert_eq!(tracks(&d.join("dist")), Some(false), "nothing added yet");
        assert!(git(&d, &["add", "main.c", "distribution.txt", "build/b.o"]));
        assert_eq!(tracks(&d.join("dist")), Some(false), "a name prefix is not a match");
        assert_eq!(tracks(&d.join("build")), Some(true));
        assert!(git(&d, &["add", "dist/a.js"]));
        assert_eq!(tracks(&d.join("dist")), Some(true));
        assert!(git(&d, &["update-index", "--index-version", "4"]));
        assert_eq!(tracks(&d.join("dist")), None, "unknown layout is never a no");
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn garbage_is_unknown() {
        assert_eq!(has_entry(b"nope", b"x"), None);
        assert_eq!(has_entry(b"DIRC\0\0\0\x02\0\0\0\x05", b"x"), None);
    }
}

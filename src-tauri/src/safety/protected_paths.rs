// Single source of truth for what can never be deleted.
// Cross-platform: separate deny-lists for macOS and Windows.

use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    Ok,
    Blocked(String),
}

pub struct ProtectedPaths;

/// v4: what kind of action is asking. Chosen by the backend, never by the
/// frontend.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PathScope {
    #[default]
    Standard,
    AppBundle,
    DuplicateCopy,
}

impl ProtectedPaths {
    /// Home directory for the CURRENT logged-in user. Never hardcode.
    pub fn home() -> PathBuf {
        dirs::home_dir().unwrap_or_else(|| PathBuf::from("/"))
    }

    /// Canonicalize a path: resolve symlinks, normalize `.` and `..`,
    /// expand `~` on Unix. Returns `None` if the path can't be resolved.
    pub fn canonical<P: AsRef<Path>>(path: P) -> Option<PathBuf> {
        let p = path.as_ref();
        let expanded = if let Some(s) = p.to_str() {
            if let Some(rest) = s.strip_prefix("~/") {
                Self::home().join(rest)
            } else if s == "~" {
                Self::home()
            } else {
                p.to_path_buf()
            }
        } else {
            p.to_path_buf()
        };
        std::fs::canonicalize(&expanded)
            .ok()
            // If canonicalize fails (path doesn't exist), fall back to the
            // syntactic normalized form. Callers separately check existence
            // before deleting.
            .or_else(|| Some(normalize(&expanded)))
    }

    /// The protected policy check — runs before every deletion attempt.
    pub fn is_allowed_for_deletion<P: AsRef<Path>>(path: P) -> Verdict {
        let Some(canon) = Self::canonical(&path) else {
            return Verdict::Blocked("Path could not be resolved.".into());
        };
        let canon_str = canon.to_string_lossy().to_string();

        // 1. Refuse the filesystem root, empty, or absurdly short paths.
        if canon_str.is_empty() || canon == PathBuf::from("/") || canon == PathBuf::from("\\") {
            return Verdict::Blocked("Refusing to delete the filesystem root.".into());
        }
        #[cfg(windows)]
        if canon_str.len() <= 3 {
            // e.g. "C:\", "D:\"
            return Verdict::Blocked("Refusing to delete a drive root.".into());
        }

        // 2. System absolute paths.
        for sys in Self::system_absolute() {
            let sysp = PathBuf::from(sys);
            if canon == sysp {
                return Verdict::Blocked(format!("System path is protected ({}).", sys));
            }
            if is_ancestor_of(&canon, &sysp) {
                // The path we would delete is an ancestor of a protected path.
                return Verdict::Blocked(format!("Refusing to delete an ancestor of {}.", sys));
            }
        }

        // 3. Personal-home protected paths — two tiers:
        //
        //    FOLDERS: can't delete the folder itself, can't delete an ancestor,
        //      but scanners CAN target items inside (e.g. a Docker cache dir
        //      inside Library/Containers, a VS Code cache dir inside
        //      Library/Application Support).
        //
        //    SUBTREES: can't delete the folder, can't delete an ancestor, AND
        //      can't delete anything inside. Reserved for user content and
        //      security-critical data: Documents, Desktop, Mail, Keychains,
        //      .ssh/.gnupg/.aws, WhatsApp subtrees, etc.
        //
        //    The SUBTREE rule is what blocks e.g.
        //      ~/Library/Group Containers/group.net.whatsapp.WhatsApp.shared/ChatStorage.sqlite
        //    from being deleted even though its parent (Group Containers) is only
        //    a FOLDER-tier protection.
        let home = Self::home();

        for rel in Self::protected_subtrees() {
            let full = home.join(rel);
            if canon == full {
                return Verdict::Blocked(format!("Personal data is protected (~/{}).", rel));
            }
            if is_ancestor_of(&canon, &full) {
                return Verdict::Blocked(format!("Refusing to delete an ancestor of ~/{}.", rel));
            }
            if is_within(&canon, &full) {
                return Verdict::Blocked(format!("Path is inside protected subtree ~/{}.", rel));
            }
        }

        for rel in Self::protected_folders() {
            let full = home.join(rel);
            if canon == full {
                return Verdict::Blocked(format!("Personal folder is protected (~/{}).", rel));
            }
            if is_ancestor_of(&canon, &full) {
                return Verdict::Blocked(format!("Refusing to delete an ancestor of ~/{}.", rel));
            }
            // Items INSIDE a protected folder are allowed — scanners target
            // specific sub-caches here (Docker, VS Code, iOS backups, etc.).
        }

        // 3a. v4: browser profiles (bookmarks, history, saved logins) and
        //     password managers, wherever a scanner found them.
        if let Some(reason) = Self::personal_store_reason(&canon, &home) {
            return Verdict::Blocked(reason);
        }

        // 3b. Phase 14: a temp folder itself is never deleted, only the
        //     entries inside it (other apps hold the folder open).
        if is_temp_root(&canon) {
            return Verdict::Blocked("Refusing to delete the temporary folder itself.".into());
        }

        // 4. Home directory itself.
        if canon == home {
            return Verdict::Blocked("The home directory itself is protected.".into());
        }

        // 5. Must live inside HOME or a system temp we own.
        if !is_within(&canon, &home) && !is_within_any_temp(&canon) {
            return Verdict::Blocked(
                "Path is outside the current user's home directory.".into(),
            );
        }

        Verdict::Ok
    }

    /// Browser profile folders and password-manager data. Caches *inside* a
    /// profile stay cleanable; the profile, and the folder holding the
    /// profiles, never are.
    fn personal_store_reason(canon: &Path, home: &Path) -> Option<String> {
        const PASSWORD_APPS: &[&str] = &["1password", "bitwarden", "keepass", "lastpass", "dashlane", "enpass", "protonpass", "proton pass", "strongbox"];
        const PROFILE_ROOTS: &[&str] = &[
            "Library/Application Support/Google/Chrome", "Library/Application Support/Google/Chrome Beta",
            "Library/Application Support/Google/Chrome Canary", "Library/Application Support/Chromium",
            "Library/Application Support/BraveSoftware/Brave-Browser", "Library/Application Support/Microsoft Edge",
            "Library/Application Support/Vivaldi", "Library/Application Support/com.operasoftware.Opera",
            "Library/Application Support/Arc/User Data", "Library/Application Support/Dia/User Data",
            "Library/Application Support/Firefox", "Library/Application Support/Firefox/Profiles",
            "Library/Application Support/zen", "Library/Application Support/zen/Profiles",
            "AppData/Local/Google/Chrome/User Data", "AppData/Local/Microsoft/Edge/User Data",
            "AppData/Local/BraveSoftware/Brave-Browser/User Data",
        ];
        let rel = canon.strip_prefix(home).ok()?;
        for c in rel.components() {
            let n = c.as_os_str().to_string_lossy().to_lowercase();
            if PASSWORD_APPS.iter().any(|a| n.contains(a)) {
                return Some("Password manager data is protected.".into());
            }
        }
        for r in PROFILE_ROOTS {
            let root = home.join(r);
            if is_ancestor_of(canon, &root) {
                return Some("It holds browser profiles (bookmarks, history, saved logins).".into());
            }
            if canon.parent().map_or(false, |p| normalize(p) == normalize(&root)) {
                let name = canon.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
                if !name.contains("cache") && name != "crashpad" {
                    return Some("Browser profiles are protected.".into());
                }
            }
        }
        None
    }

    /// v4: deletion policy by kind of request. `Standard` is the original
    /// policy, unchanged. The other two are narrower doors for actions the
    /// user started on a specific screen; each accepts only one shape of
    /// path and still refuses everything system- or credential-related.
    pub fn check_scope<P: AsRef<Path>>(scope: PathScope, path: P) -> Verdict {
        match scope {
            PathScope::Standard => Self::is_allowed_for_deletion(path),
            PathScope::AppBundle => Self::is_allowed_app_bundle(path),
            PathScope::DuplicateCopy => Self::is_allowed_duplicate_copy(path),
        }
    }

    /// An application bundle the user chose to uninstall: `X.app` in
    /// /Applications or ~/Applications (at most one folder deep). Never
    /// Apple's, never one inside another bundle, never MacBot itself.
    pub fn is_allowed_app_bundle<P: AsRef<Path>>(path: P) -> Verdict {
        let Some(canon) = Self::canonical(&path) else {
            return Verdict::Blocked("Path could not be resolved.".into());
        };
        Self::app_bundle_verdict(&canon, &[PathBuf::from("/Applications"), Self::home().join("Applications")])
    }

    pub(crate) fn app_bundle_verdict(canon: &Path, roots: &[PathBuf]) -> Verdict {
        let no = |s: &str| Verdict::Blocked(s.to_string());
        if !canon.extension().map_or(false, |e| e.eq_ignore_ascii_case("app")) {
            return no("Not an application.");
        }
        let depth = roots.iter().find_map(|r| {
            let r = std::fs::canonicalize(r).unwrap_or_else(|_| r.clone());
            canon.strip_prefix(&r).ok().map(|rel| rel.components().count())
        });
        match depth {
            Some(1) | Some(2) => {}
            _ => return no("Only apps in your Applications folders can be uninstalled."),
        }
        if canon.ancestors().skip(1).any(|a| a.extension().map_or(false, |e| e.eq_ignore_ascii_case("app"))) {
            return no("This app is part of another app.");
        }
        if std::env::current_exe().map_or(false, |e| std::fs::canonicalize(&e).unwrap_or(e).starts_with(canon)) {
            return no("MacBot can't uninstall itself. Drag it to the Trash instead.");
        }
        let id = crate::discovery::attribution::read_identity(canon, false).bundle_id;
        if id.as_deref().map_or(false, |i| i.to_ascii_lowercase().starts_with("com.apple.")) {
            return no("Apple apps are part of macOS and are never removed.");
        }
        Verdict::Ok
    }

    /// One extra copy of a file whose twin was just verified byte for byte.
    /// Personal folders are allowed here (that is where duplicates are), but
    /// only plain, visible files: never inside a package or library, iCloud
    /// or other synced folders, app data, or a file that looks like a
    /// database.
    pub fn is_allowed_duplicate_copy<P: AsRef<Path>>(path: P) -> Verdict {
        let Some(canon) = Self::canonical(&path) else {
            return Verdict::Blocked("Path could not be resolved.".into());
        };
        let no = |s: &str| Verdict::Blocked(s.to_string());
        let home = std::fs::canonicalize(Self::home()).unwrap_or_else(|_| Self::home());
        let Ok(rel) = canon.strip_prefix(&home) else {
            return no("Only files in your home folder can be removed as duplicates.");
        };
        if !std::fs::symlink_metadata(&canon).map_or(false, |m| m.is_file()) {
            return no("Not a regular file.");
        }
        if Self::is_content_off_limits(&canon) {
            return no("This location holds private data.");
        }
        let parts: Vec<String> = rel.components().map(|c| c.as_os_str().to_string_lossy().to_lowercase()).collect();
        if parts.len() < 2 || parts[0] == "library" || parts[0] == "appdata" {
            return no("App data is never removed as a duplicate.");
        }
        if parts.iter().any(|p| p.starts_with('.')) {
            return no("Hidden files are never removed as duplicates.");
        }
        if parts.iter().any(|p| p.contains("onedrive") || p.contains("dropbox") || p.contains("google drive") || p.contains("icloud")) {
            return no("This file is in a synced folder; removing it here removes it on your other devices.");
        }
        const PACKAGES: &[&str] = &[
            "app", "photoslibrary", "photolibrary", "aplibrary", "musiclibrary", "tvlibrary", "imovielibrary", "fcpbundle",
            "logicx", "band", "bundle", "framework", "xcodeproj", "xcworkspace", "pkg", "rtfd", "sparsebundle", "lrdata", "lrlibrary",
        ];
        for dir in &parts[..parts.len() - 1] {
            if dir.rsplit_once('.').map_or(false, |(_, e)| PACKAGES.contains(&e)) {
                return no("This file is inside a library or package that needs it.");
            }
        }
        const DATABASES: &[&str] = &["sqlite", "sqlite3", "sqlite-wal", "sqlite-shm", "db", "db3", "db-wal", "db-shm", "realm", "mdb", "kdbx", "keychain", "keychain-db", "lrcat"];
        if parts.last().and_then(|n| n.rsplit_once('.')).map_or(false, |(_, e)| DATABASES.contains(&e)) {
            return no("Database files are never removed as duplicates.");
        }
        Verdict::Ok
    }

    /// Is the path allowed to be *scanned* (read-only)?
    /// More permissive than deletion — reading never destroys.
    pub fn is_scannable<P: AsRef<Path>>(path: P) -> bool {
        let Some(canon) = Self::canonical(&path) else {
            return false;
        };
        is_within(&canon, &Self::home()) || is_within_any_temp(&canon)
    }

    /// Phase 14: may a content-reading scanner (duplicate hashing, image
    /// decoding, media sizing) look inside this path? False for mail,
    /// messages, keychains, cookies, credentials and chat stores — even when
    /// the user points a scan at a folder that contains them.
    pub fn is_content_off_limits<P: AsRef<Path>>(path: P) -> bool {
        let p = normalize(path);
        let home = Self::home();
        Self::content_off_limits().iter().any(|rel| is_within(&p, &home.join(rel)))
    }

    #[cfg(target_os = "macos")]
    fn content_off_limits() -> &'static [&'static str] {
        &[
            "Library/Mail", "Library/Messages", "Library/Keychains",
            "Library/Passwords", "Library/Cookies", "Library/Safari",
            "Library/Reminders", "Library/Calendars", "Library/AddressBook",
            "Library/Sync Services", "Library/Accounts",
            ".ssh", ".gnupg", ".aws",
            "Library/Group Containers/group.net.whatsapp.WhatsApp.shared",
            "Library/Containers/net.whatsapp.WhatsApp",
        ]
    }
    #[cfg(target_os = "windows")]
    fn content_off_limits() -> &'static [&'static str] {
        &[
            "AppData\\Roaming\\Microsoft\\Windows\\Cookies",
            "AppData\\Roaming\\Microsoft\\Credentials",
            "AppData\\Roaming\\Microsoft\\Protect",
            "AppData\\Roaming\\Microsoft\\Outlook",
            "AppData\\Roaming\\Mozilla\\Firefox\\Profiles",
            "AppData\\Roaming\\Signal",
            ".ssh", ".gnupg", ".aws",
        ]
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    fn content_off_limits() -> &'static [&'static str] {
        &[".ssh", ".gnupg", ".aws", ".password-store", ".mozilla", ".thunderbird"]
    }

    #[cfg(target_os = "macos")]
    fn system_absolute() -> &'static [&'static str] {
        &[
            "/", "/System", "/System/Volumes", "/System/Library",
            "/System/Applications", "/private", "/private/var",
            "/private/etc", "/var", "/etc", "/usr", "/bin", "/sbin",
            "/Applications", "/opt", "/opt/homebrew",
            "/opt/homebrew/Cellar", "/opt/homebrew/var",
            "/opt/homebrew/Caskroom", "/usr/local",
            "/usr/local/Homebrew", "/Library",
            "/Library/Application Support", "/Volumes", "/dev",
            "/cores",
        ]
    }

    #[cfg(target_os = "windows")]
    fn system_absolute() -> &'static [&'static str] {
        &[
            "C:\\", "C:\\Windows", "C:\\Windows\\System32",
            "C:\\Windows\\SysWOW64", "C:\\Program Files",
            "C:\\Program Files (x86)", "C:\\ProgramData",
            "C:\\Boot", "C:\\Recovery", "C:\\Users\\Default",
            "C:\\Users\\Public", "C:\\$Recycle.Bin",
            "C:\\System Volume Information",
        ]
    }

    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    fn system_absolute() -> &'static [&'static str] {
        &["/", "/etc", "/usr", "/bin", "/sbin", "/var", "/root", "/opt"]
    }

    /// Subtree-protected: cannot delete the folder, an ancestor, OR any
    /// path INSIDE. Reserved for user content and security-critical data.
    #[cfg(target_os = "macos")]
    fn protected_subtrees() -> &'static [&'static str] {
        &[
            // User content
            "Documents", "Desktop", "Pictures", "Movies", "Music", "Public",
            // Mail / messaging / identity / credentials
            "Library/Mail", "Library/Messages", "Library/Keychains",
            "Library/Passwords", "Library/Cookies",
            "Library/Reminders", "Library/Calendars", "Library/AddressBook",
            "Library/Sync Services",
            // Cloud sync (iCloud Drive etc.). v4: every iCloud container,
            // not only WhatsApp's; removing one removes it on all devices.
            "Library/CloudStorage", "Library/Mobile Documents",
            ".ssh", ".gnupg", ".aws",
            // WhatsApp — chats, media, iCloud backup archives
            "Library/Group Containers/group.net.whatsapp.WhatsApp.shared",
            "Library/Containers/net.whatsapp.WhatsApp",
            "Library/Mobile Documents/57T9237FN3~net~whatsapp~WhatsApp",
        ]
    }
    /// Folder-protected: cannot delete the folder or an ancestor, but
    /// scanners MAY target specific items INSIDE (e.g. app cache subdirs
    /// inside Library/Application Support).
    #[cfg(target_os = "macos")]
    fn protected_folders() -> &'static [&'static str] {
        &[
            "Downloads",
            "Library/Application Support", "Library/Containers",
            "Library/Group Containers",
            "Library/PersonalAssistant", "Library/Preferences",
            "Library/Safari",
            ".config",
        ]
    }

    #[cfg(target_os = "windows")]
    fn protected_subtrees() -> &'static [&'static str] {
        &[
            "Documents", "Desktop", "Pictures", "Videos", "Music",
            "Contacts", "Favorites", "Links",
            "OneDrive",
            "AppData\\Roaming\\Microsoft\\Windows\\Cookies",
            "AppData\\Roaming\\Microsoft\\Signatures",
            "AppData\\Roaming\\Microsoft\\Outlook",
            "AppData\\Roaming\\Mozilla\\Firefox\\Profiles",
            "AppData\\Roaming\\Signal",
            "AppData\\Roaming\\Slack\\storage",
            ".ssh", ".gnupg", ".aws",
        ]
    }
    #[cfg(target_os = "windows")]
    fn protected_folders() -> &'static [&'static str] {
        &["Downloads"]
    }

    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    fn protected_subtrees() -> &'static [&'static str] {
        &["Documents", "Desktop", "Pictures", "Videos", "Music",
          ".ssh", ".gnupg"]
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    fn protected_folders() -> &'static [&'static str] {
        &["Downloads", ".config"]
    }
}

/// Syntactically normalize a path (no filesystem I/O). Handles `.` and `..`.
fn normalize<P: AsRef<Path>>(p: P) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in p.as_ref().components() {
        use std::path::Component::*;
        match comp {
            CurDir => {}
            ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// Is `haystack` inside (or equal to) `container`?
fn is_within(haystack: &Path, container: &Path) -> bool {
    let h = normalize(haystack);
    let c = normalize(container);
    if h == c { return true; }
    h.starts_with(&c)
}

/// The inverse — is `container` inside (or equal to) `haystack`?
/// Used to reject deletions whose target CONTAINS a protected path.
fn is_ancestor_of(haystack: &Path, container: &Path) -> bool {
    let h = normalize(haystack);
    let c = normalize(container);
    if h == c { return true; }
    c.starts_with(&h)
}

/// Phase 14: the temp folders themselves (system and this user's).
fn is_temp_root(canon: &Path) -> bool {
    #[cfg(unix)]
    let fixed = ["/tmp", "/private/tmp", "/var/tmp"];
    #[cfg(windows)]
    let fixed = ["C:\\Windows\\Temp"];
    if fixed.iter().any(|t| normalize(canon) == normalize(t)) {
        return true;
    }
    let user = std::env::temp_dir();
    let user = std::fs::canonicalize(&user).unwrap_or(user);
    normalize(canon) == normalize(&user)
}

fn is_within_any_temp(path: &Path) -> bool {
    #[cfg(target_os = "macos")]
    let temps: &[&str] = &[
        "/tmp", "/private/tmp", "/var/tmp",
        // v3.0.1: macOS's per-user $TMPDIR lives under /var/folders/XX/YYY/T/
        // and /private/var/folders/XX/YYY/T/. Previous versions refused every
        // path here, which both blocked temp cleanup on real Macs AND broke
        // five safety tests that write fixtures to std::env::temp_dir().
        // macOS periodically purges /var/folders itself, so the policy's
        // intent (scoped-to-OS-temp) is preserved.
        "/var/folders", "/private/var/folders",
    ];
    #[cfg(all(unix, not(target_os = "macos")))]
    let temps: &[&str] = &["/tmp", "/private/tmp", "/var/tmp"];
    #[cfg(windows)]
    let temps: &[&str] = &["C:\\Windows\\Temp"];
    for t in temps {
        if is_within(path, Path::new(t)) {
            return true;
        }
    }
    false
}

// ─── Tests ────────────────────────────────────────────────────────
#[cfg(test)]
mod tests {
    #[test]
    fn temp_folder_itself_is_never_deletable() {
        let t = std::fs::canonicalize(std::env::temp_dir()).unwrap();
        assert!(matches!(ProtectedPaths::is_allowed_for_deletion(&t), Verdict::Blocked(_)));
        #[cfg(unix)]
        assert!(matches!(ProtectedPaths::is_allowed_for_deletion("/tmp"), Verdict::Blocked(_)));
    }

    #[test]
    fn content_off_limits_covers_credentials_not_user_files() {
        let home = ProtectedPaths::home();
        assert!(ProtectedPaths::is_content_off_limits(home.join(".ssh")));
        assert!(ProtectedPaths::is_content_off_limits(home.join(".ssh/id_ed25519")));
        assert!(ProtectedPaths::is_content_off_limits(home.join(".gnupg/x/../pubring.kbx")));
        assert!(!ProtectedPaths::is_content_off_limits(home.join("Downloads/a.zip")));
        assert!(!ProtectedPaths::is_content_off_limits(home.join(".sshx")));
        assert!(!ProtectedPaths::is_content_off_limits(&home));
    }

    use super::*;

    fn expect_blocked(p: &str) {
        match ProtectedPaths::is_allowed_for_deletion(p) {
            Verdict::Blocked(_) => {}
            Verdict::Ok => panic!("expected {} to be BLOCKED", p),
        }
    }
    fn expect_ok(p: &str) {
        match ProtectedPaths::is_allowed_for_deletion(p) {
            Verdict::Ok => {}
            Verdict::Blocked(r) => panic!("expected {} to be OK, got: {}", p, r),
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn documents_protected() {
        let home = ProtectedPaths::home();
        expect_blocked(home.join("Documents").to_string_lossy().as_ref());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn system_protected() {
        expect_blocked("/");
        expect_blocked("/System");
        expect_blocked("/private");
        expect_blocked("/Applications");
        expect_blocked("/opt/homebrew");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn npm_cache_allowed() {
        let home = ProtectedPaths::home();
        expect_ok(home.join(".npm").to_string_lossy().as_ref());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn traversal_attempt_blocked() {
        let home = ProtectedPaths::home();
        // ~/Library/Caches/../../Documents resolves to ~/Documents → blocked
        let path = home.join("Library/Caches/../../Documents");
        expect_blocked(path.to_string_lossy().as_ref());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn other_users_home_blocked() {
        expect_blocked("/Users/AnotherPerson");
        expect_blocked("/Users/AnotherPerson/Documents/whatever.txt");
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn windows_system_protected() {
        expect_blocked("C:\\");
        expect_blocked("C:\\Windows");
        expect_blocked("C:\\Program Files");
    }

    // ─── WhatsApp protection (critical) ─────────────────────────
    #[cfg(target_os = "macos")]
    #[test]
    fn whatsapp_shared_blocked() {
        let home = ProtectedPaths::home();
        let p = home.join("Library/Group Containers/group.net.whatsapp.WhatsApp.shared");
        expect_blocked(p.to_string_lossy().as_ref());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn whatsapp_container_blocked() {
        let home = ProtectedPaths::home();
        let p = home.join("Library/Containers/net.whatsapp.WhatsApp");
        expect_blocked(p.to_string_lossy().as_ref());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn whatsapp_icloud_backup_blocked() {
        let home = ProtectedPaths::home();
        let p = home.join("Library/Mobile Documents/57T9237FN3~net~whatsapp~WhatsApp");
        expect_blocked(p.to_string_lossy().as_ref());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn whatsapp_chatstorage_blocked() {
        let home = ProtectedPaths::home();
        let p = home.join("Library/Group Containers/group.net.whatsapp.WhatsApp.shared/ChatStorage.sqlite");
        expect_blocked(p.to_string_lossy().as_ref());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn whatsapp_media_archive_blocked() {
        let home = ProtectedPaths::home();
        let p = home.join("Library/Mobile Documents/57T9237FN3~net~whatsapp~WhatsApp/Accounts/foo/Media.tar");
        expect_blocked(p.to_string_lossy().as_ref());
    }

    // Regression guard: folder-tier protection must still allow scanners to
    // target children (Docker's own cache, VS Code's cache, iOS backups).
    #[cfg(target_os = "macos")]
    #[test]
    fn docker_cache_inside_containers_allowed() {
        let home = ProtectedPaths::home();
        let p = home.join("Library/Containers/com.docker.docker/Data/vms/0/data/Docker.raw");
        expect_ok(p.to_string_lossy().as_ref());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn vscode_cache_inside_app_support_allowed() {
        let home = ProtectedPaths::home();
        let p = home.join("Library/Application Support/Code/CachedData");
        expect_ok(p.to_string_lossy().as_ref());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn ios_backup_inside_app_support_allowed() {
        let home = ProtectedPaths::home();
        let p = home.join("Library/Application Support/MobileSync/Backup/abc123");
        expect_ok(p.to_string_lossy().as_ref());
    }

    // ─── v4 ───────────────────────────────────────────────────────

    #[test]
    fn browser_profiles_and_password_managers_are_never_allowed() {
        let h = ProtectedPaths::home();
        for rel in [
            "Library/Application Support/Google",
            "Library/Application Support/Google/Chrome",
            "Library/Application Support/Google/Chrome/Default",
            "Library/Application Support/Google/Chrome/Profile 2",
            "Library/Application Support/Firefox/Profiles/abc.default",
            "Library/Group Containers/2BUA8C4S2C.com.1password",
            "Library/Caches/com.bitwarden.desktop",
        ] {
            assert!(matches!(ProtectedPaths::is_allowed_for_deletion(h.join(rel)), Verdict::Blocked(_)), "{}", rel);
        }
        assert_eq!(ProtectedPaths::is_allowed_for_deletion(h.join("Library/Application Support/Google/Chrome/Default/Code Cache")), Verdict::Ok);
    }

    fn app_at(root: &Path, rel: &str, id: &str) -> PathBuf {
        let p = root.join(rel);
        std::fs::create_dir_all(p.join("Contents")).unwrap();
        std::fs::write(
            p.join("Contents/Info.plist"),
            format!("<?xml version=\"1.0\"?><plist version=\"1.0\"><dict><key>CFBundleIdentifier</key><string>{}</string></dict></plist>", id),
        )
        .unwrap();
        p
    }

    #[test]
    fn only_third_party_apps_in_application_folders_can_be_uninstalled() {
        let root = std::env::temp_dir().join(format!("mc-apps-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let root = root.canonicalize().unwrap();
        let roots = [root.clone()];
        let ok = |p: &Path| ProtectedPaths::app_bundle_verdict(p, &roots) == Verdict::Ok;
        assert!(ok(&app_at(&root, "Foo.app", "com.foo.Foo")));
        assert!(ok(&app_at(&root, "Suite/Bar.app", "com.foo.Bar")));
        assert!(!ok(&app_at(&root, "Safari.app", "com.apple.Safari")));
        assert!(!ok(&app_at(&root, "Foo.app/Contents/Helper.app", "com.foo.Helper")));
        assert!(!ok(&app_at(&root, "a/b/Deep.app", "com.foo.Deep")));
        assert!(!ok(&root), "the folder itself");
        assert!(!ok(Path::new("/System/Applications/Mail.app")));
        // Opening this door does not open the standard one.
        assert!(matches!(ProtectedPaths::is_allowed_for_deletion("/Applications/Foo.app"), Verdict::Blocked(_)));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn duplicate_scope_refuses_libraries_app_data_and_outside_home() {
        let h = ProtectedPaths::home();
        for p in [h.join("Library/x/a.bin"), h.join(".ssh/id"), h.clone(), PathBuf::from("/etc/hosts"), h.join("Documents")] {
            assert!(matches!(ProtectedPaths::is_allowed_duplicate_copy(&p), Verdict::Blocked(_)), "{:?}", p);
        }
    }
}

// v3.1: category + safety classification for the storage map.
//
// Evidence-based, path-driven, and conservative:
//   - A rule names the category AND the safety class, with a plain-language
//     explanation. Nothing is "Safe" unless it is a verified, regenerable
//     location; unknown caches are Review; personal data is Protected;
//     anything we don't understand is Unclassified.
//   - Hidden does not mean unnecessary, and it does not mean critical.
//   - These classes describe the map. Deletion still happens only through
//     `ScanItem`s and `DeletionEngine`, which re-checks `ProtectedPaths`.
//
// Paths are classified relative to the current user's home (never a
// hardcoded user) or by absolute system location. On macOS, paths seen
// through the data volume (/System/Volumes/Data/…) are normalised to their
// firmlinked form first.

use crate::discovery::attribution::{AppIndex, Attribution};
use crate::models::{SafetyClass, StorageCategory};
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Debug, Clone)]
pub struct Class {
    pub category: StorageCategory,
    pub safety: SafetyClass,
    pub explanation: &'static str,
}

const fn c(category: StorageCategory, safety: SafetyClass, explanation: &'static str) -> Class {
    Class { category, safety, explanation }
}

use SafetyClass::{Protected, Review, Safe, Unclassified};
use StorageCategory as K;

/// Folder names that hold regenerable cache data inside an app's folder.
const CACHE_DIR_NAMES: &[&str] = &[
    "cache", "caches", "code cache", "gpucache", "cacheddata", "shadercache",
    "grshadercache", "dawncache", "dawngraphitecache", "dawnwebgpucache", "component_crx_cache",
    "cachestorage", "cached", "media cache", "media cache files", "thumbnails",
];

/// Cache folders under ~/Library/Caches whose contents are verified to be
/// rebuilt automatically by their tool (mirrors the cleanup scanners).
const KNOWN_REGENERABLE_CACHES: &[&str] = &[
    "homebrew", "pip", "yarn", "pnpm", "cocoapods", "ms-playwright", "go-build",
    "node-gyp", "typescript", "com.apple.dt.xcode", "org.swift.swiftpm", "jetbrains",
    "electron", "electron-builder", "deno", "bun", "puppeteer", "huggingface",
];

const BROWSER_SUPPORT: &[&str] = &[
    "google", "bravesoftware", "firefox", "mozilla", "microsoft edge", "arc", "vivaldi",
    "com.operasoftware.opera", "chromium", "the browser company", "orion", "dia",
];

const BROWSER_CACHES: &[&str] = &[
    "google", "bravesoftware", "firefox", "mozilla", "microsoft edge", "com.apple.safari",
    "company.thebrowser.browser", "company.thebrowser.dia", "com.operasoftware.opera", "vivaldi",
    "chromium", "com.google.chrome", "org.mozilla.firefox", "com.brave.browser",
];

const MESSAGING_NAMES: &[&str] = &[
    "whatsapp", "telegram", "telegram desktop", "discord", "slack", "microsoft teams",
    "teams", "zoom.us", "signal", "viber", "skype", "wechat", "line", "element", "messenger",
];

const MESSAGING_IDS: &[&str] = &[
    "net.whatsapp", "whatsapp", "ru.keepcoder.telegram", "org.telegram", "com.hnc.discord",
    "com.tinyspeck.slackmacgap", "com.microsoft.teams", "us.zoom", "org.whispersystems.signal",
    "com.viber", "com.skype", "com.tencent.xinwechat", "jp.naver.line",
];

const VM_MARKERS: &[&str] = &[
    "com.docker.docker", "parallels", "virtual machines.localized", "virtualbox vms", "utm",
    "com.utmapp.utm", "vmware fusion", "com.vmware.fusion", "orbstack", "dev.orbstack",
    "colima", ".colima", "lima", ".lima", "multipass",
];

const PACKAGE_VM_EXT: &[&str] = &[".vmwarevm", ".pvm", ".utm", ".vbox"];
const ARCHIVE_EXT: &[&str] = &["zip", "tar", "gz", "tgz", "bz2", "xz", "7z", "rar", "zst", "lz4", "cpio"];
const IMAGE_EXT: &[&str] = &["dmg", "iso", "pkg", "mpkg", "img", "sparseimage", "toast", "xip", "ipsw"];
const VM_DISK_EXT: &[&str] = &["vdi", "vmdk", "qcow2", "vhd", "vhdx", "hdd", "raw"];
const PHOTO_EXT: &[&str] = &["jpg", "jpeg", "png", "heic", "heif", "gif", "tif", "tiff", "webp", "raw", "cr2", "cr3", "nef", "arw", "dng", "orf", "rw2", "psd"];
const VIDEO_EXT: &[&str] = &["mp4", "mov", "m4v", "mkv", "avi", "wmv", "flv", "webm", "mts", "m2ts", "3gp", "braw", "r3d"];
const AUDIO_EXT: &[&str] = &["mp3", "m4a", "aac", "wav", "flac", "aiff", "aif", "ogg", "opus", "alac", "caf"];

/// File types for the "by type" view: a plain statement about the name's
/// extension, independent of where the file is.
pub const FILE_KINDS: &[(&str, &str)] = &[
    ("photos", "Photos & images"), ("videos", "Videos"), ("audio", "Music & audio"), ("documents", "Documents"),
    ("archives", "Archives"), ("installers", "Disk images & installers"), ("virtual-disks", "Virtual machine disks"),
    ("code", "Source code"), ("programs", "Programs & libraries"), ("databases", "Databases"), ("models", "AI model files"),
    ("logs", "Logs"), ("other", "Other types"), ("none", "No file type"),
];

pub fn file_kind(name: &str) -> usize {
    let Some((stem, ext)) = name.rsplit_once('.') else { return 13 };
    if stem.is_empty() || ext.is_empty() {
        return 13;
    }
    // Lower-cased on the stack: this runs once per file.
    let mut buf = [0u8; 12];
    let b = ext.as_bytes();
    if b.len() > buf.len() || !b.is_ascii() {
        return 12;
    }
    for (o, i) in buf.iter_mut().zip(b) {
        *o = i.to_ascii_lowercase();
    }
    let e = std::str::from_utf8(&buf[..b.len()]).unwrap_or("");
    match e {
        "raw" => 0, // a photo far more often than a disk
        _ if PHOTO_EXT.contains(&e) => 0,
        _ if VIDEO_EXT.contains(&e) => 1,
        _ if AUDIO_EXT.contains(&e) => 2,
        "pdf" | "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "pages" | "numbers" | "key" | "txt" | "rtf" | "md" | "csv" | "epub" | "odt" => 3,
        _ if ARCHIVE_EXT.contains(&e) => 4,
        _ if IMAGE_EXT.contains(&e) => 5,
        _ if VM_DISK_EXT.contains(&e) => 6,
        "js" | "mjs" | "cjs" | "ts" | "tsx" | "jsx" | "rs" | "py" | "go" | "java" | "kt" | "swift" | "c" | "h" | "cc" | "cpp" | "hpp" | "m" | "mm" | "rb" | "php" | "cs" | "html" | "css" | "scss"
        | "json" | "yaml" | "yml" | "toml" | "xml" | "sh" | "map" | "vue" | "svelte" => 7,
        "dylib" | "so" | "a" | "o" | "dll" | "exe" | "rlib" | "rmeta" | "node" | "wasm" | "jar" | "class" | "pyc" | "bin" => 8,
        "db" | "sqlite" | "sqlite3" | "db-wal" | "sqlite-wal" | "realm" | "ldb" | "mdb" => 9,
        "gguf" | "safetensors" | "onnx" | "pt" | "pth" | "mlmodel" | "ggml" => 10,
        "log" => 11,
        _ => 12,
    }
}

/// Firmlinked top-level folders of the macOS data volume. A path under
/// /System/Volumes/Data/<one of these> is shown as /<one of these>.
const FIRMLINKED: &[&str] = &["Users", "Applications", "Library", "private", "opt", "usr", "cores", "sw", "Volumes"];
pub const MAC_DATA_VOLUME: &str = "/System/Volumes/Data";

/// Map a data-volume path to the path users know. Pure string work.
pub fn display_path(p: &Path) -> PathBuf {
    if let Ok(rest) = p.strip_prefix(MAC_DATA_VOLUME) {
        if let Some(first) = rest.components().next() {
            let f = first.as_os_str().to_string_lossy();
            if FIRMLINKED.iter().any(|x| *x == f) {
                return Path::new("/").join(rest);
            }
        }
    }
    p.to_path_buf()
}

pub struct Classifier {
    home: PathBuf,
    apps: Option<Arc<AppIndex>>,
}

fn lc(s: &str) -> String {
    s.to_ascii_lowercase()
}

fn is_cache_name(name_lc: &str) -> bool {
    CACHE_DIR_NAMES.contains(&name_lc)
}

impl Classifier {
    pub fn new(home: PathBuf, apps: Option<Arc<AppIndex>>) -> Self {
        Self { home, apps }
    }

    pub fn home(&self) -> &Path {
        &self.home
    }

    /// Classify a directory. `parent` is the parent's class when walking;
    /// deep inside an app folder the parent's verdict is kept so app
    /// attribution runs once per app folder, not once per sub-folder.
    pub fn classify_dir(&self, raw: &Path, parent: Option<&Class>) -> Class {
        let p = display_path(raw);
        let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let name_lc = lc(&name);

        // Packages that are one thing to the user.
        if name_lc.ends_with(".app") && !crate::discovery::attribution::looks_reverse_dns(&name_lc) {
            return c(K::Applications, Protected, "An application. Remove apps by dragging them to the Trash in Finder or with their own uninstaller.");
        }
        if name_lc.ends_with(".photoslibrary") {
            return c(K::Photos, Protected, "A Photos library. Your photos and edits live here — Mac Cleaner never touches it.");
        }
        if PACKAGE_VM_EXT.iter().any(|e| name_lc.ends_with(e)) {
            return c(K::VirtualMachines, Protected, "A virtual machine. Delete it from its own app if you no longer need it.");
        }
        if name_lc.ends_with(".sparsebundle") {
            return c(K::DiskImagesInstallers, Review, "A disk image bundle (often a backup or encrypted image). Check what it holds before removing it.");
        }

        let rule = self.rule(&p, &name_lc, parent);
        // A cache folder inside an app's data is regenerable, but we have
        // not verified this particular app, so it is Review — never Safe.
        if is_cache_name(&name_lc)
            && matches!(rule.category, K::ApplicationSupport | K::Messaging | K::Browsers | K::AppRemnants | K::Other | K::HiddenFiles | K::DeveloperData)
            && rule.safety != Safe
        {
            let cat = if rule.category == K::Browsers { K::Browsers } else { K::ApplicationCaches };
            return c(cat, Review, "A cache folder inside an app's data. Apps normally rebuild caches, but quit the app first and review before removing.");
        }
        rule
    }

    fn rule(&self, p: &Path, name_lc: &str, parent: Option<&Class>) -> Class {
        if let Ok(rel) = p.strip_prefix(&self.home) {
            let comps: Vec<String> = rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
            return self.home_rule(&comps, parent);
        }
        self.absolute_rule(p, name_lc, parent)
    }

    fn home_rule(&self, comps: &[String], parent: Option<&Class>) -> Class {
        let first = match comps.first() {
            None => return c(K::Other, Unclassified, "Your home folder."),
            Some(f) => f.as_str(),
        };
        let f = lc(first);
        match f.as_str() {
            "library" => self.library_rule(&comps[1..], parent),
            "desktop" => c(K::Desktop, Protected, "Files on your Desktop. Personal — review them yourself in Finder."),
            "documents" => c(K::Documents, Protected, "Your documents. Personal — Mac Cleaner never removes them."),
            "downloads" => c(K::Downloads, Review, "Things you downloaded. Often installers and archives you no longer need — review each one."),
            "pictures" => c(K::Photos, Protected, "Your pictures and photo libraries."),
            "movies" | "videos" => c(K::Videos, Protected, "Your videos and video projects."),
            "music" => c(K::Music, Protected, "Your music, GarageBand and Logic projects."),
            "applications" => c(K::Applications, Protected, "Apps installed just for your account."),
            ".trash" => c(K::Trash, Review, "Items already in the Trash. Empty the Trash in Finder to free this space."),
            "public" => c(K::Other, Protected, "Your Public folder, shared with other users on this Mac."),
            "dropbox" | "box" | "google drive" | "icloud drive (archive)" | "creative cloud files" => {
                c(K::CloudStorage, Protected, "A cloud-sync folder. Deleting here deletes in the cloud too.")
            }
            x if x.starts_with("onedrive") || x.starts_with("dropbox (") => {
                c(K::CloudStorage, Protected, "A cloud-sync folder. Deleting here deletes in the cloud too.")
            }
            ".android" => {
                if comps.get(1).map(|s| lc(s)) == Some("avd".into()) {
                    c(K::Emulators, Review, "Android emulator images. Remove unused devices from Android Studio's Device Manager.")
                } else {
                    c(K::DeveloperData, Review, "Android SDK settings and caches.")
                }
            }
            ".cache" => c(K::ApplicationCaches, Review, "A shared cache folder used by command-line tools. Usually rebuilt on demand."),
            ".npm" | ".yarn" | ".pnpm-store" | ".cargo" | ".rustup" | ".gradle" | ".m2" | ".cocoapods" | ".gem" | ".pyenv"
            | ".conda" | "miniconda3" | "anaconda3" | "miniforge3" | ".nvm" | ".bun" | ".deno" | ".pub-cache" | ".dartserver"
            | "go" | ".swiftpm" | ".vscode" | ".cursor" | ".expo" | ".rbenv" | ".sdkman" | ".nuget" | ".dotnet" | ".julia"
            | ".stack" | ".ghcup" | ".cabal" | ".opam" | ".local" | ".pyenv-cache" | ".ollama" | ".lmstudio" | ".kube" | ".terraform.d" => {
                if f == ".ollama" || f == ".lmstudio" {
                    c(K::DeveloperData, Review, "Locally downloaded AI models. Large; remove models you no longer use from the app itself.")
                } else if f == ".local" {
                    c(K::ApplicationSupport, Protected, "Data for command-line tools (~/.local).")
                } else {
                    c(K::DeveloperData, Review, "Developer tool data: toolchains, packages and caches. Use the tool's own clean command where one exists.")
                }
            }
            ".docker" | ".colima" | ".lima" | ".orbstack" | "parallels" | "virtual machines.localized" | "virtualbox vms" => {
                c(K::VirtualMachines, Protected, "Virtual machine or container storage. Manage it from its own app.")
            }
            ".config" => c(K::ApplicationSupport, Protected, "Settings for command-line tools and apps."),
            ".ssh" | ".gnupg" | ".aws" | ".password-store" => c(K::Other, Protected, "Keys and credentials. Never removed, never read."),
            x if x.starts_with('.') => c(K::HiddenFiles, Unclassified, "A hidden file or folder in your home folder, usually settings or data for a tool. Mac Cleaner can't tell what owns it."),
            _ => c(K::Other, Unclassified, "A folder in your home folder that doesn't belong to a known category."),
        }
    }

    fn library_rule(&self, rest: &[String], parent: Option<&Class>) -> Class {
        let Some(first) = rest.first() else {
            return c(K::SystemData, Protected, "Your Library folder: settings, app data and caches. macOS hides it in Finder. Never removed as a whole.");
        };
        let f = lc(first);
        let second = rest.get(1).map(|s| lc(s));
        match f.as_str() {
            "caches" => {
                let Some(s) = second.as_deref() else {
                    return c(K::ApplicationCaches, Review, "Application caches. Apps rebuild these, but unknown caches are kept for review.");
                };
                if s == "temporaryitems" {
                    return c(K::TemporaryFiles, Review, "Temporary items macOS keeps for apps.");
                }
                if BROWSER_CACHES.contains(&s) {
                    return c(K::Browsers, Safe, "A browser's disk cache. The browser downloads it again as needed; quit the browser first.");
                }
                if KNOWN_REGENERABLE_CACHES.contains(&s) {
                    return c(K::ApplicationCaches, Safe, "A tool cache that is verified to be rebuilt automatically.");
                }
                if rest.len() >= 3 {
                    if let Some(pc) = parent {
                        return pc.clone();
                    }
                }
                match self.attribute(s) {
                    Attribution::Remnant => c(K::AppRemnants, Review, "A cache left by an app that doesn't appear to be installed any more."),
                    Attribution::Apple => c(K::ApplicationCaches, Review, "A macOS cache. macOS rebuilds and trims these itself."),
                    _ => c(K::ApplicationCaches, Review, "An app's cache. Apps rebuild caches, but quit the app and review before removing."),
                }
            }
            "logs" => {
                if second.as_deref() == Some("diagnosticreports") {
                    c(K::LogsDiagnostics, Review, "Crash and hang reports. Useful for troubleshooting; safe to remove once a problem is solved.")
                } else {
                    c(K::LogsDiagnostics, Review, "App logs. Usually safe to remove; recent ones help with troubleshooting.")
                }
            }
            "application support" => self.app_data_rule(rest, "Application Support", parent),
            "containers" | "daemon containers" => self.app_data_rule(rest, "Containers", parent),
            "group containers" => self.app_data_rule(rest, "Group Containers", parent),
            "saved application state" => c(K::ApplicationSupport, Review, "Saved window state so apps reopen where you left them. Small; rebuilt automatically."),
            "httpstorages" | "webkit" => c(K::ApplicationCaches, Review, "Web data stored by apps (caches and site storage). Some apps keep sign-ins here."),
            "cookies" => c(K::Browsers, Protected, "Cookies keep you signed in. Never removed automatically."),
            "safari" => c(K::Browsers, Protected, "Safari history, bookmarks and settings."),
            "developer" => match second.as_deref() {
                Some("coresimulator") => c(K::Emulators, Review, "iOS / watchOS simulators. Remove old ones from Xcode → Settings → Platforms, or with the cleanup scan."),
                Some("xcode") => match rest.get(2).map(|s| lc(s)).as_deref() {
                    Some("deriveddata") => c(K::DeveloperData, Safe, "Xcode build products. Rebuilt on the next build."),
                    Some("archives") => c(K::DeveloperData, Protected, "Xcode archives of apps you shipped. Keep them if you need to symbolicate crash reports."),
                    _ => c(K::DeveloperData, Review, "Xcode data such as device support files."),
                },
                _ => c(K::DeveloperData, Review, "Developer tool data."),
            },
            "messages" | "mail" => c(K::Messaging, Protected, "Your messages or email. Never read, never removed."),
            "mobile documents" | "cloudstorage" => c(K::CloudStorage, Protected, "iCloud Drive and cloud-provider files. Deleting here deletes in the cloud too."),
            "keychains" | "accounts" | "passwords" | "calendars" | "reminders" | "addressbook" => {
                c(K::SystemData, Protected, "Personal data and credentials kept by macOS. Never read, never removed.")
            }
            "preferences" => c(K::ApplicationSupport, Protected, "App settings."),
            "photos" => c(K::Photos, Protected, "Photos data."),
            "metadata" | "biome" | "trial" | "duetexpertcenter" | "suggestions" | "identityservices" | "homekit" | "sharing"
            | "assistant" | "personalassistant" | "intelligenceplatform" | "fonts" | "keyboard" | "spelling" | "sounds" => {
                c(K::SystemData, Protected, "Data macOS manages for you (search index, suggestions, fonts, settings).")
            }
            _ => c(K::SystemData, Unclassified, "A folder in your Library that isn't in a known category."),
        }
    }

    /// ~/Library/Application Support|Containers|Group Containers/<x>/…
    fn app_data_rule(&self, rest: &[String], kind: &str, parent: Option<&Class>) -> Class {
        let Some(x) = rest.get(1) else {
            return c(K::ApplicationSupport, Protected, "Where apps keep their data. Never removed as a whole.");
        };
        // Deeper than the app folder: keep the app folder's verdict.
        if rest.len() >= 3 {
            if let Some(pc) = parent {
                return pc.clone();
            }
        }
        let x_lc = lc(x);
        if x_lc == "mobilesync" {
            return c(K::SystemData, Review, "iPhone and iPad backups made by Finder. Manage them in Finder → your device → Manage Backups.");
        }
        if x_lc == "crashreporter" {
            return c(K::LogsDiagnostics, Review, "Crash reporter data.");
        }
        if VM_MARKERS.iter().any(|m| x_lc == *m || x_lc.starts_with(m)) {
            return c(K::VirtualMachines, Review, "Virtual machine or container disk data. Large; manage it from the app (e.g. Docker → Settings → Resources).");
        }
        if kind == "Application Support" && BROWSER_SUPPORT.contains(&x_lc.as_str()) {
            return c(K::Browsers, Protected, "Browser profiles: bookmarks, history, passwords, cookies and extensions. Never cleaned automatically.");
        }
        if MESSAGING_NAMES.contains(&x_lc.as_str()) || MESSAGING_IDS.iter().any(|id| x_lc.contains(id)) {
            return c(K::Messaging, Protected, "Messaging app data: chats, databases and media. Never read; never removed automatically.");
        }
        match self.attribute(&x_lc) {
            Attribution::Apple => c(K::SystemData, Protected, "Data for a macOS component or Apple app."),
            Attribution::Remnant => c(K::AppRemnants, Review, "Data from an app that doesn't appear to be installed any more. If you still use it from another location, keep it."),
            Attribution::Unknown => c(K::ApplicationSupport, Unclassified, "App data Mac Cleaner can't link to an installed app."),
            _ => c(K::ApplicationSupport, Protected, "An installed app's data. It may hold your documents, settings or sign-ins."),
        }
    }

    fn attribute(&self, folder_lc: &str) -> Attribution {
        match &self.apps {
            Some(idx) => idx.attribute_name(folder_lc),
            None => {
                if folder_lc.starts_with("com.apple.") || folder_lc.starts_with("group.com.apple.") {
                    Attribution::Apple
                } else {
                    Attribution::Unknown
                }
            }
        }
    }

    fn absolute_rule(&self, p: &Path, name_lc: &str, parent: Option<&Class>) -> Class {
        let s = p.to_string_lossy();
        let under = |prefix: &str| s == prefix || s.starts_with(&format!("{}/", prefix));
        if under("/Applications") || under("/System/Applications") {
            return c(K::Applications, Protected, "Installed applications.");
        }
        if under("/Library/Caches") || under("/var/cache") {
            return c(K::ApplicationCaches, Review, "System-wide caches. macOS and apps rebuild them.");
        }
        if under("/Library/Logs") || under("/private/var/log") || under("/var/log") {
            return c(K::LogsDiagnostics, Review, "System-wide logs.");
        }
        if under("/Library/Application Support") {
            return c(K::ApplicationSupport, Protected, "System-wide app data (shared by all users).");
        }
        if under("/Library/Developer") {
            return c(K::DeveloperData, Protected, "Developer tools installed for all users (e.g. Command Line Tools).");
        }
        if under("/Library/Updates") {
            return c(K::SystemData, Review, "Downloaded macOS updates. macOS removes them after installing.");
        }
        if under("/private/var/folders") || under("/var/folders") || under("/private/tmp") || under("/tmp") || under("/var/tmp") || under("/private/var/tmp") {
            return c(K::TemporaryFiles, Review, "Temporary and per-user cache files. Apps may be using them right now; macOS clears them on restart.");
        }
        if under("/private/var/vm") {
            return c(K::SystemData, Protected, "Swap and sleep image. macOS manages these itself.");
        }
        if under("/cores") {
            return c(K::LogsDiagnostics, Review, "Core dumps from crashed processes.");
        }
        if under("/opt/homebrew") || under("/usr/local") || under("/opt") || under("/nix") || under("/sw") {
            return c(K::DeveloperData, Protected, "Installed command-line tools (e.g. Homebrew). Remove them with their package manager.");
        }
        if under("/Users/Shared") {
            return c(K::Other, Unclassified, "Files shared by all users of this Mac.");
        }
        if under("/Users") || under("/home") {
            return c(K::Other, Protected, "Another user's files. Only that user can manage them.");
        }
        if under("/Volumes") || under("/media") || under("/mnt") || under("/run/media") {
            let _ = parent;
            if name_lc.starts_with('.') {
                return c(K::ExternalDrives, Unclassified, "Hidden data on another volume.");
            }
            return c(K::ExternalDrives, Unclassified, "Files on another volume (external drive, disk image or second disk).");
        }
        if under("/Library") || under("/System") || under("/private") || under("/usr") || under("/bin") || under("/sbin") || under("/etc") || under("/var") {
            return c(K::SystemData, Protected, "macOS system files. Mac Cleaner never removes them.");
        }
        if let Some(pc) = parent {
            return pc.clone();
        }
        c(K::Other, Unclassified, "A location that doesn't belong to a known category.")
    }

    /// Category/safety for a file, from its extension and its folder.
    /// Only personal / general folders are re-categorised by file type, so a
    /// zip inside an app's support folder stays that app's data.
    pub fn classify_file(&self, name: &str, dir: &Class) -> (StorageCategory, SafetyClass) {
        let general = matches!(dir.category, K::Downloads | K::Documents | K::Desktop | K::Other | K::HiddenFiles | K::ExternalDrives);
        if !general {
            return (dir.category, dir.safety);
        }
        let ext = match name.rsplit_once('.') {
            Some((stem, e)) if !stem.is_empty() => e.to_ascii_lowercase(),
            _ => return (dir.category, dir.safety),
        };
        let ext = ext.as_str();
        let review_in_downloads = if dir.category == K::Downloads { Review } else { dir.safety };
        if ARCHIVE_EXT.contains(&ext) {
            return (K::Archives, review_in_downloads);
        }
        if IMAGE_EXT.contains(&ext) {
            return (K::DiskImagesInstallers, review_in_downloads);
        }
        if VM_DISK_EXT.contains(&ext) {
            return (K::VirtualMachines, dir.safety);
        }
        if PHOTO_EXT.contains(&ext) {
            return (K::Photos, dir.safety);
        }
        if VIDEO_EXT.contains(&ext) {
            return (K::Videos, dir.safety);
        }
        if AUDIO_EXT.contains(&ext) {
            return (K::Music, dir.safety);
        }
        (dir.category, dir.safety)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cl() -> Classifier {
        Classifier::new(PathBuf::from("/Users/alex"), None)
    }

    fn at(p: &str) -> Class {
        cl().classify_dir(Path::new(p), None)
    }

    #[test]
    fn file_kinds() {
        let k = |n| FILE_KINDS[file_kind(n)].0;
        assert_eq!([k("A.HEIC"), k("x.dmg"), k("a.tar.gz"), k(".zshrc"), k("Makefile"), k("a.unknownextension"), k("m.gguf"), k("a.é")],
            ["photos", "installers", "archives", "none", "none", "other", "models", "other"]);
    }

    #[test]
    fn personal_folders_are_protected() {
        for p in ["/Users/alex/Documents", "/Users/alex/Desktop/x", "/Users/alex/Pictures", "/Users/alex/Movies/a"] {
            assert_eq!(at(p).safety, SafetyClass::Protected, "{}", p);
        }
        assert_eq!(at("/Users/alex/Downloads").safety, SafetyClass::Review);
    }

    #[test]
    fn unknown_caches_are_review_known_ones_safe() {
        assert_eq!(at("/Users/alex/Library/Caches/com.unknown.thing").safety, SafetyClass::Review);
        assert_eq!(at("/Users/alex/Library/Caches/Homebrew").safety, SafetyClass::Safe);
        let chrome = at("/Users/alex/Library/Caches/Google");
        assert_eq!((chrome.category, chrome.safety), (StorageCategory::Browsers, SafetyClass::Safe));
    }

    #[test]
    fn hidden_is_not_assumed_junk_or_critical() {
        let h = at("/Users/alex/.someconfig");
        assert_eq!((h.category, h.safety), (StorageCategory::HiddenFiles, SafetyClass::Unclassified));
        assert_eq!(at("/Users/alex/.ssh").safety, SafetyClass::Protected);
    }

    #[test]
    fn messaging_and_browsers_protected() {
        let w = at("/Users/alex/Library/Group Containers/group.net.whatsapp.WhatsApp.shared");
        assert_eq!((w.category, w.safety), (StorageCategory::Messaging, SafetyClass::Protected));
        let b = at("/Users/alex/Library/Application Support/Google");
        assert_eq!((b.category, b.safety), (StorageCategory::Browsers, SafetyClass::Protected));
    }

    #[test]
    fn cache_subfolder_inside_app_data_is_review_never_safe() {
        let parent = at("/Users/alex/Library/Application Support/Slack");
        let k = cl().classify_dir(Path::new("/Users/alex/Library/Application Support/Slack/Cache"), Some(&parent));
        assert_eq!((k.category, k.safety), (StorageCategory::ApplicationCaches, SafetyClass::Review));
    }

    #[test]
    fn data_volume_paths_are_normalised() {
        assert_eq!(display_path(Path::new("/System/Volumes/Data/Users/alex/Documents")), PathBuf::from("/Users/alex/Documents"));
        assert_eq!(display_path(Path::new("/System/Volumes/Data/.Spotlight-V100")), PathBuf::from("/System/Volumes/Data/.Spotlight-V100"));
        assert_eq!(at("/System/Volumes/Data/Users/alex/Documents").category, StorageCategory::Documents);
    }

    #[test]
    fn system_and_other_users() {
        assert_eq!(at("/System/Library").safety, SafetyClass::Protected);
        assert_eq!(at("/Users/sam").safety, SafetyClass::Protected);
        assert_eq!(at("/private/var/folders/xy/abc").category, StorageCategory::TemporaryFiles);
        assert_eq!(at("/Library/Developer/CommandLineTools").category, StorageCategory::DeveloperData);
    }

    #[test]
    fn files_by_type_only_in_general_folders() {
        let c = cl();
        let dl = at("/Users/alex/Downloads");
        assert_eq!(c.classify_file("Installer.dmg", &dl), (StorageCategory::DiskImagesInstallers, SafetyClass::Review));
        assert_eq!(c.classify_file("photos.zip", &dl).0, StorageCategory::Archives);
        let docs = at("/Users/alex/Documents");
        assert_eq!(c.classify_file("clip.mov", &docs), (StorageCategory::Videos, SafetyClass::Protected));
        let app = at("/Users/alex/Library/Application Support/SomeApp");
        assert_eq!(c.classify_file("bundle.zip", &app).0, app.category);
    }

    #[test]
    fn packages_are_single_units() {
        assert_eq!(at("/Users/alex/Pictures/Photos Library.photoslibrary").category, StorageCategory::Photos);
        assert_eq!(at("/Applications/Safari.app").category, StorageCategory::Applications);
        assert_eq!(at("/Users/alex/Library/Caches/com.vendor.app").category, StorageCategory::ApplicationCaches);
        assert_eq!(at("/Users/alex/Parallels/Win.pvm").category, StorageCategory::VirtualMachines);
    }
}

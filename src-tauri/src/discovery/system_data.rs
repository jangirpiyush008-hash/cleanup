// v3.1: System Data Explorer.
//
// "System Data" is a macOS storage-accounting bucket, not a folder. This
// lists the discoverable locations that usually make it up, each with its
// own measured size (or an honest status when it couldn't be measured).
// Locations not covered by the walk are measured on their own, with an
// entry budget so one huge folder can't stall the report.

use crate::models::{InspectionStatus, SafetyClass, SystemDataEntry};
use std::path::{Path, PathBuf};

pub struct Def {
    pub id: &'static str,
    pub label: &'static str,
    /// Relative to home when it starts with "~/", else absolute.
    pub path: &'static str,
    pub component: &'static str,
    pub safety: SafetyClass,
    pub cleanup: &'static str,
    pub explanation: &'static str,
}

use SafetyClass::{Protected, Review, Safe, Unclassified};

pub const DEFS: &[Def] = &[
    Def { id: "user-caches", label: "Your app caches", path: "~/Library/Caches", component: "Apps", safety: Review,
        cleanup: "Smart Scan lists caches one by one; verified ones are Safe, the rest need review.",
        explanation: "Caches apps keep to start faster. They are rebuilt when needed." },
    Def { id: "user-logs", label: "Your app logs", path: "~/Library/Logs", component: "Apps", safety: Review,
        cleanup: "Smart Scan lists logs; old ones can go to the Trash.",
        explanation: "Logs apps write while they run." },
    Def { id: "diagnostic-reports", label: "Crash & diagnostic reports", path: "~/Library/Logs/DiagnosticReports", component: "macOS", safety: Review,
        cleanup: "Safe to remove once you don't need them for troubleshooting.",
        explanation: "Reports macOS writes when an app crashes or hangs." },
    Def { id: "app-support", label: "App data (Application Support)", path: "~/Library/Application Support", component: "Apps", safety: Protected,
        cleanup: "Never bulk-removed. See Applications for each app's share, and remnants of removed apps.",
        explanation: "Where apps keep their databases, downloads and settings. Often the biggest part of System Data." },
    Def { id: "containers", label: "Sandboxed app data (Containers)", path: "~/Library/Containers", component: "Apps", safety: Protected,
        cleanup: "Managed per app. Mac Cleaner never bulk-removes containers.",
        explanation: "Private storage of sandboxed apps (App Store apps, many Apple apps)." },
    Def { id: "group-containers", label: "Shared app data (Group Containers)", path: "~/Library/Group Containers", component: "Apps", safety: Protected,
        cleanup: "Never bulk-removed; it often holds chats and documents (WhatsApp, Office).",
        explanation: "Data shared between an app and its extensions or sister apps." },
    Def { id: "ios-backups", label: "iPhone & iPad backups", path: "~/Library/Application Support/MobileSync/Backup", component: "Finder", safety: Review,
        cleanup: "Remove old backups in Finder → your device → Manage Backups.",
        explanation: "Local backups of your devices. Often several GB each." },
    Def { id: "simulators", label: "Xcode simulators", path: "~/Library/Developer/CoreSimulator", component: "Xcode", safety: Review,
        cleanup: "Remove unused simulators from Xcode, or with Smart Scan.",
        explanation: "iOS, watchOS and visionOS simulator devices and runtimes." },
    Def { id: "derived-data", label: "Xcode build data", path: "~/Library/Developer/Xcode/DerivedData", component: "Xcode", safety: Safe,
        cleanup: "Safe: Xcode rebuilds it. Smart Scan offers it.",
        explanation: "Intermediate build products." },
    Def { id: "device-support", label: "Xcode device support", path: "~/Library/Developer/Xcode/iOS DeviceSupport", component: "Xcode", safety: Review,
        cleanup: "Old iOS versions can go; Xcode downloads them again when you connect a device.",
        explanation: "Debug symbols copied from devices you connected." },
    Def { id: "mail", label: "Mail", path: "~/Library/Mail", component: "Mail", safety: Protected,
        cleanup: "Manage in Mail. Never read or removed by Mac Cleaner.",
        explanation: "Downloaded email and attachments." },
    Def { id: "messages", label: "Messages", path: "~/Library/Messages", component: "Messages", safety: Protected,
        cleanup: "Manage in Messages → Settings → Keep messages. Never read or removed by Mac Cleaner.",
        explanation: "Your iMessage/SMS history and attachments." },
    Def { id: "icloud-drive", label: "iCloud Drive (local copies)", path: "~/Library/Mobile Documents", component: "iCloud", safety: Protected,
        cleanup: "Turn on \"Optimise Mac Storage\" to let macOS keep only recent files locally.",
        explanation: "Files from iCloud Drive kept on this Mac." },
    Def { id: "cloud-storage", label: "Cloud providers (Dropbox, OneDrive, Google Drive…)", path: "~/Library/CloudStorage", component: "File Provider", safety: Protected,
        cleanup: "Use the provider's \"online-only\" option to free space.",
        explanation: "Files from cloud-storage apps kept on this Mac." },
    Def { id: "saved-state", label: "Saved app state", path: "~/Library/Saved Application State", component: "macOS", safety: Review,
        cleanup: "Small; rebuilt automatically.",
        explanation: "Window positions so apps reopen where you left them." },
    Def { id: "webkit", label: "Web data stored by apps", path: "~/Library/WebKit", component: "Apps", safety: Review,
        cleanup: "Review per app; some keep sign-ins here.",
        explanation: "Web caches and site storage of apps that show web content." },
    Def { id: "metadata", label: "Search & suggestions data", path: "~/Library/Metadata", component: "macOS", safety: Protected,
        cleanup: "Managed by macOS.",
        explanation: "Spotlight and system suggestion indexes." },
    Def { id: "trash", label: "Trash", path: "~/.Trash", component: "Finder", safety: Review,
        cleanup: "Empty the Trash in Finder.",
        explanation: "Items you've already moved to the Trash still use space until it is emptied." },
    Def { id: "user-temp", label: "Your temporary files", path: "$TMP", component: "macOS", safety: Review,
        cleanup: "macOS clears these on restart. Apps may be using them now.",
        explanation: "Per-user temporary files and caches under /private/var/folders." },
    Def { id: "system-caches", label: "System caches", path: "/Library/Caches", component: "macOS", safety: Review,
        cleanup: "Managed by macOS; Mac Cleaner doesn't remove them.",
        explanation: "Caches shared by all users." },
    Def { id: "system-logs", label: "System logs", path: "/Library/Logs", component: "macOS", safety: Review,
        cleanup: "Managed by macOS.",
        explanation: "Logs written by the system and installers." },
    Def { id: "system-app-support", label: "App data for all users", path: "/Library/Application Support", component: "Apps", safety: Protected,
        cleanup: "Never removed by Mac Cleaner.",
        explanation: "Shared data of apps and drivers installed for every user." },
    Def { id: "updates", label: "Downloaded macOS updates", path: "/Library/Updates", component: "Software Update", safety: Review,
        cleanup: "macOS removes them after installing.",
        explanation: "Updates waiting to be installed." },
    Def { id: "vm", label: "Swap & sleep image", path: "/private/var/vm", component: "macOS", safety: Protected,
        cleanup: "Managed by macOS; shrinks after a restart.",
        explanation: "Virtual memory swap files and the hibernation image." },
    Def { id: "var-log", label: "Unix logs", path: "/private/var/log", component: "macOS", safety: Review,
        cleanup: "Rotated by macOS automatically.",
        explanation: "Low-level system logs." },
    Def { id: "homebrew", label: "Homebrew", path: "/opt/homebrew", component: "Homebrew", safety: Protected,
        cleanup: "Run `brew cleanup` yourself; Smart Scan lists Homebrew's download cache.",
        explanation: "Command-line tools installed with Homebrew (Apple silicon)." },
    Def { id: "homebrew-intel", label: "Homebrew (Intel)", path: "/usr/local/Homebrew", component: "Homebrew", safety: Protected,
        cleanup: "Run `brew cleanup` yourself.",
        explanation: "Homebrew on Intel Macs." },
];

/// Entries that macOS does not let an app measure. Listed so they are never
/// mistaken for zero.
pub fn unmeasurable() -> Vec<SystemDataEntry> {
    vec![
        SystemDataEntry {
            id: "snapshots".into(),
            label: "Local Time Machine & APFS snapshots".into(),
            path: "/".into(),
            status: InspectionStatus::Unsupported,
            logical_bytes: 0,
            allocated_bytes: 0,
            file_count: 0,
            modified: None,
            component: "Time Machine / APFS".into(),
            safety: Protected,
            cleanup: "macOS deletes local snapshots automatically when space is needed. Mac Cleaner never deletes snapshots.".into(),
            explanation: "Snapshots hold older versions of changed files. Their size is not visible to apps without administrator tools, so it is not included here.".into(),
            fda_may_help: false,
        },
        SystemDataEntry {
            id: "purgeable".into(),
            label: "Purgeable space".into(),
            path: "/".into(),
            status: InspectionStatus::Unsupported,
            logical_bytes: 0,
            allocated_bytes: 0,
            file_count: 0,
            modified: None,
            component: "macOS".into(),
            safety: Unclassified,
            cleanup: "macOS frees it on its own when an app needs space.".into(),
            explanation: "Space macOS can reclaim (optimised iCloud files, caches, snapshots). Finder counts it as available; the free space shown here does not.".into(),
            fda_may_help: false,
        },
    ]
}

/// The per-user temporary folder (`$TMPDIR`'s parent on macOS:
/// /private/var/folders/xx/yyyy/).
pub fn user_temp_root() -> Option<PathBuf> {
    let t = std::env::temp_dir();
    let t = t.canonicalize().unwrap_or(t);
    if cfg!(target_os = "macos") && t.file_name().map(|n| n == "T").unwrap_or(false) {
        return t.parent().map(Path::to_path_buf);
    }
    Some(t)
}

pub fn resolve(def: &Def, home: &Path) -> Option<PathBuf> {
    if def.path == "$TMP" {
        return user_temp_root();
    }
    if let Some(rest) = def.path.strip_prefix("~/") {
        return Some(home.join(rest));
    }
    if cfg!(target_os = "macos") {
        Some(PathBuf::from(def.path))
    } else {
        // Absolute macOS locations don't exist elsewhere; skip them.
        None
    }
}

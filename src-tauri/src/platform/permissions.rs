// Phase 3: permission manager.
//
// macOS: Full Disk Access detection via probe-and-observe. There is no
// official API to query TCC — Apple deliberately doesn't expose one. The
// honest way is to try reading a file only accessible with FDA and
// interpret the result. If EACCES comes back, FDA is not granted. If the
// open succeeds, FDA is granted. If every probe path is missing (Safari
// not installed, no Mail account, no Messages), we report Unknown and
// tell the user so — we don't guess.
//
// Windows: query the process token's elevation state and surface it
// honestly. We do NOT auto-elevate the whole app. Per-operation elevation
// is a Phase 10 concern (specific delete that needs admin).
//
// Hard rules enforced here:
//   - Never read or write the TCC database.
//   - Never run `sudo` / `tccutil` on the user's behalf.
//   - Never silently change permissions.
//   - Always deep-link to the OS's own settings page so the user approves
//     in the native UI.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum PermissionStatus {
    Granted,
    Denied,
    /// We detected the permission isn't applicable on this OS.
    NotApplicable,
    /// Every probe target was missing / couldn't be classified. Do not
    /// present this as "denied" — we genuinely don't know.
    Unknown,
}

impl PermissionStatus {
    pub fn label(self) -> &'static str {
        match self {
            PermissionStatus::Granted => "Granted",
            PermissionStatus::Denied => "Not granted",
            PermissionStatus::NotApplicable => "Not applicable",
            PermissionStatus::Unknown => "Unknown",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Permission {
    /// Stable id — frontend uses it to render the right icon / deep-link.
    pub id: String,
    pub name: String,
    pub status: PermissionStatus,
    /// Why Mac Cleaner wants this permission.
    pub why: String,
    /// Which scanners / features become accessible once granted.
    pub unlocks: Vec<String>,
    pub how_to_enable: String,
    pub how_to_revoke: String,
    /// `x-apple.systempreferences:` URL (macOS) or `ms-settings:` URL
    /// (Windows) to jump straight to the right pane. Opened via the
    /// `opener` plugin — never via `sudo` / shell.
    pub deep_link: Option<String>,
    /// macOS Full Disk Access requires relaunch to take effect.
    pub requires_relaunch: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PermissionReport {
    pub platform: String,
    pub permissions: Vec<Permission>,
    /// One-line summary — e.g. "Full Disk Access is granted; every
    /// scanner can run." Rendered at the top of the permission screen.
    pub overall_summary: String,
}

pub fn probe_all() -> PermissionReport {
    #[cfg(target_os = "macos")]
    {
        probe_macos()
    }
    #[cfg(target_os = "windows")]
    {
        probe_windows()
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        PermissionReport {
            platform: std::env::consts::OS.into(),
            permissions: vec![],
            overall_summary: "No OS-specific permissions on this platform.".into(),
        }
    }
}

// ─── macOS ────────────────────────────────────────────────────────

#[cfg(target_os = "macos")]
fn probe_macos() -> PermissionReport {
    let fda = probe_full_disk_access_macos();
    let fda_unlocks = vec![
        "Safari cache".into(),
        "Mail attachments size".into(),
        "Messages cache".into(),
        "iOS backups scanner".into(),
        "WhatsApp analyzer".into(),
        "App caches under ~/Library/Containers".into(),
    ];

    let fda_enable_text =
        "1. Open System Settings → Privacy & Security → Full Disk Access.\n\
         2. Click the + button and add Mac Cleaner (or enable its existing row).\n\
         3. Quit and reopen Mac Cleaner — the change only takes effect after relaunch.";

    let mut permissions = vec![Permission {
        id: "full-disk-access".into(),
        name: "Full Disk Access".into(),
        status: fda,
        why: "Lets Mac Cleaner read protected locations under ~/Library \
              (Safari, Mail, Messages, Containers, Mobile Documents) so \
              scans report real sizes instead of empty results. We never \
              write to these — read-only."
            .into(),
        unlocks: fda_unlocks,
        how_to_enable: fda_enable_text.into(),
        how_to_revoke: "System Settings → Privacy & Security → Full Disk Access → \
                        toggle Mac Cleaner off. Takes effect on next launch."
            .into(),
        deep_link: Some(
            "x-apple.systempreferences:com.apple.settings.PrivacySecurity.extension?Privacy_AllFiles"
                .into(),
        ),
        requires_relaunch: true,
    }];

    // Removable volumes — new permission class since macOS 13. Same
    // probe-less reporting: we tell the user how to enable it but can't
    // query it reliably without touching TCC.
    permissions.push(Permission {
        id: "removable-volumes".into(),
        name: "Removable volumes".into(),
        status: PermissionStatus::Unknown,
        why: "Required before Mac Cleaner can scan external drives, USB \
              sticks, or SD cards (External Drive scan mode)."
            .into(),
        unlocks: vec!["External drive scan".into()],
        how_to_enable: "System Settings → Privacy & Security → Files and \
                        Folders → Removable Volumes → enable Mac Cleaner."
            .into(),
        how_to_revoke: "Same pane; toggle Mac Cleaner off.".into(),
        deep_link: Some(
            "x-apple.systempreferences:com.apple.settings.PrivacySecurity.extension?Privacy_RemovableVolumes"
                .into(),
        ),
        requires_relaunch: false,
    });

    let overall = match fda {
        PermissionStatus::Granted => {
            "Full Disk Access is granted — every scanner can run against protected locations."
                .into()
        }
        PermissionStatus::Denied => {
            "Full Disk Access is not granted. Some scanners will return empty results for \
             protected locations. Click Grant below to open System Settings."
                .into()
        }
        PermissionStatus::Unknown => {
            "Couldn't determine Full Disk Access status (no probe paths available on this \
             system). You can still grant it explicitly."
                .into()
        }
        PermissionStatus::NotApplicable => "Not applicable on this macOS version.".into(),
    };

    PermissionReport {
        platform: "macos".into(),
        permissions,
        overall_summary: overall,
    }
}

/// FDA probe. Phase 14: list (never open) folders that macOS only lets an
/// app list with Full Disk Access. EPERM/EACCES → Denied, a listing →
/// Granted. No database or mail file is ever opened. If none of the
/// folders exist (no Safari history, no Mail…), report Unknown.
#[cfg(target_os = "macos")]
fn probe_full_disk_access_macos() -> PermissionStatus {
    let home = crate::platform::home();
    // Order matters — most-likely-present first.
    let candidates: [std::path::PathBuf; 4] = [
        home.join("Library/Safari"),
        home.join("Library/Mail"),
        home.join("Library/Messages"),
        home.join("Library/Application Support/MobileSync/Backup"),
    ];

    for c in candidates {
        if !c.exists() {
            continue; // Not present — can't test with this one.
        }
        match std::fs::read_dir(&c) {
            Ok(_) => return PermissionStatus::Granted,
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
                return PermissionStatus::Denied
            }
            Err(_) => continue, // some other error — try the next probe
        }
    }
    PermissionStatus::Unknown
}

// ─── Windows ──────────────────────────────────────────────────────

#[cfg(target_os = "windows")]
fn probe_windows() -> PermissionReport {
    let elevated = is_elevated_windows();
    let status = if elevated { PermissionStatus::Granted } else { PermissionStatus::Denied };

    let permissions = vec![Permission {
        id: "elevation".into(),
        name: "Administrator elevation".into(),
        status,
        why: "Mac Cleaner runs as a normal user by default — intentional. Specific \
              cleanup operations (e.g. clearing system temp under C:\\Windows\\Temp) \
              may need elevation; you'll be prompted per-operation via UAC. \
              This panel just reports your current elevation level."
            .into(),
        unlocks: vec![
            "C:\\Windows\\Temp cleanup".into(),
            "ProgramData cache clearing".into(),
        ],
        how_to_enable: "Right-click Mac Cleaner → Run as administrator. We recommend \
                        NOT doing this — launch normally and let UAC prompt per-operation."
            .into(),
        how_to_revoke: "Close and relaunch normally.".into(),
        deep_link: None,
        requires_relaunch: true,
    }];

    let overall = if elevated {
        "Running elevated — everything accessible. Note: Mac Cleaner never requires \
         this; launching normally is safer."
            .into()
    } else {
        "Running as a normal user — the recommended default. You'll be prompted via \
         UAC if any specific cleanup needs admin rights."
            .into()
    };

    PermissionReport {
        platform: "windows".into(),
        permissions,
        overall_summary: overall,
    }
}

#[cfg(target_os = "windows")]
fn is_elevated_windows() -> bool {
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY};
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    unsafe {
        let mut token: HANDLE = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
            return false;
        }
        let mut elevation = TOKEN_ELEVATION::default();
        let mut ret_len: u32 = 0;
        let ok = GetTokenInformation(
            token,
            TokenElevation,
            Some(&mut elevation as *mut _ as *mut _),
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut ret_len,
        )
        .is_ok();
        let _ = windows::Win32::Foundation::CloseHandle(token);
        ok && elevation.TokenIsElevated != 0
    }
}

// ─── Tests ────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probe_all_returns_a_report() {
        let r = probe_all();
        assert!(!r.platform.is_empty());
        assert!(!r.overall_summary.is_empty());
        // Permissions must each have a non-empty name and why.
        for p in &r.permissions {
            assert!(!p.id.is_empty(), "permission needs an id");
            assert!(!p.name.is_empty(), "permission needs a name");
            assert!(!p.why.is_empty(), "permission needs a why");
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_reports_full_disk_access_permission() {
        let r = probe_all();
        assert_eq!(r.platform, "macos");
        let fda = r.permissions.iter().find(|p| p.id == "full-disk-access");
        assert!(fda.is_some(), "macOS report must include full-disk-access");
        let fda = fda.unwrap();
        assert!(fda.requires_relaunch, "FDA grant requires relaunch to take effect");
        assert!(fda.deep_link.as_deref().unwrap_or("").contains("Privacy_AllFiles"));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_reports_removable_volumes_permission() {
        let r = probe_all();
        assert!(r.permissions.iter().any(|p| p.id == "removable-volumes"));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn fda_probe_returns_one_of_the_expected_states() {
        // Can't assert a specific state — depends on test machine's TCC
        // config. But the function must not panic and must return a
        // valid variant.
        let s = probe_full_disk_access_macos();
        assert!(matches!(
            s,
            PermissionStatus::Granted | PermissionStatus::Denied | PermissionStatus::Unknown
        ));
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn windows_reports_elevation_permission() {
        let r = probe_all();
        assert_eq!(r.platform, "windows");
        assert!(r.permissions.iter().any(|p| p.id == "elevation"));
    }
}

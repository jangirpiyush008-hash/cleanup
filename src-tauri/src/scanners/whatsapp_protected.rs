use crate::models::{Category, RiskLevel, ScanError, ScanItem};
use crate::platform;
use crate::safety::deletion::measure_size;
use crate::scanners::{ScanOutcome, Scanner};

/// WhatsApp data footprint — reported as PROTECTED, never as a cleanup
/// candidate. The purpose of this scanner is to surface the sizes so the
/// user sees exactly how much WhatsApp occupies — and the frontend's
/// Protected shield can display them with the correct "never touched"
/// treatment.
///
/// We never emit these as `SafeToClean` or `Review`. The deletion engine
/// already refuses these paths at [protected_paths] regardless; the item's
/// `RiskLevel::Protected` means the UI won't even show a tick box.
pub struct WhatsAppProtectedScanner;

#[cfg(target_os = "macos")]
const WHATSAPP_PATHS: &[(&str, &str, &str)] = &[
    (
        "Library/Group Containers/group.net.whatsapp.WhatsApp.shared",
        "WhatsApp — shared data (messages & attachments)",
        "Message database (ChatStorage.sqlite), media, voice notes, documents.",
    ),
    (
        "Library/Containers/net.whatsapp.WhatsApp",
        "WhatsApp — app container",
        "WhatsApp's app sandbox: settings, cache, local state.",
    ),
    (
        "Library/Mobile Documents/57T9237FN3~net~whatsapp~WhatsApp",
        "WhatsApp — iCloud backup archive",
        "iCloud-synced WhatsApp backups: Media.tar, Video.tar, Document.tar.",
    ),
];

#[cfg(not(target_os = "macos"))]
const WHATSAPP_PATHS: &[(&str, &str, &str)] = &[];

impl Scanner for WhatsAppProtectedScanner {
    fn name(&self) -> &'static str { "whatsapp protected" }

    fn scan(&self) -> ScanOutcome {
        let home = platform::home();
        let mut items = Vec::new();
        let mut errors = Vec::new();

        for (rel, display, explain) in WHATSAPP_PATHS {
            let path = home.join(rel);
            if !path.exists() { continue; }
            match measure_size(&path) {
                Ok(size) => {
                    items.push(ScanItem::new(
                        path.to_string_lossy().into_owned(),
                        size,
                        *display,
                        Category::Other,
                        RiskLevel::Protected,
                        *explain,
                        "This data is PROTECTED. Mac Cleanup will never move, modify, or \
                         delete it. If you want to free this space, do it from WhatsApp \
                         itself (Settings → Storage and Data).",
                        Some("WhatsApp".into()),
                    ));
                }
                Err(e) => errors.push(ScanError {
                    scanner: "whatsapp protected".into(),
                    path: path.to_string_lossy().into_owned(),
                    reason: format!("{}", e),
                }),
            }
        }
        ScanOutcome { items, errors }
    }
}

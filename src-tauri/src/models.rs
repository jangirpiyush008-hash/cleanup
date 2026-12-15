// Shared data types. Serde-serializable so the frontend receives them as
// plain JSON via Tauri IPC. The frontend never touches the filesystem
// directly — it only asks the Rust core to do things and displays the
// results.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "kebab-case")]
pub enum RiskLevel {
    SafeToClean,
    Review,
    Protected,
}

impl RiskLevel {
    pub fn label(self) -> &'static str {
        match self {
            RiskLevel::SafeToClean => "Safe to clean",
            RiskLevel::Review => "Review",
            RiskLevel::Protected => "Protected",
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "kebab-case")]
pub enum Category {
    BrowserCache,
    ApplicationCache,
    DeveloperCache,
    PackageManager,
    Logs,
    Temp,
    LargeFile,
    Duplicate,
    Xcode,
    Homebrew,
    Docker,
    Snapshots,
    SystemManaged,
    Other,
}

impl Category {
    pub fn label(self) -> &'static str {
        match self {
            Category::BrowserCache => "Browser caches",
            Category::ApplicationCache => "Application caches",
            Category::DeveloperCache => "Developer caches",
            Category::PackageManager => "Package managers",
            Category::Logs => "Logs",
            Category::Temp => "Temporary files",
            Category::LargeFile => "Large files",
            Category::Duplicate => "Duplicates",
            Category::Xcode => "Xcode",
            Category::Homebrew => "Homebrew",
            Category::Docker => "Docker",
            Category::Snapshots => "System snapshots",
            Category::SystemManaged => "System managed",
            Category::Other => "Other",
        }
    }
}

/// One discovered file or directory. `path` is a canonical absolute path
/// captured at scan time. `id` is a deterministic hash of the path so the
/// frontend can identify the item across events.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScanItem {
    pub id: String,
    pub path: String,
    pub size: u64,
    pub display_name: String,
    pub category: Category,
    pub risk: RiskLevel,
    pub explanation: String,
    pub recovery: String,
    /// Which application (by user-facing name) should be closed before
    /// cleaning this item. `None` if any running state is fine.
    pub requires_app_closed: Option<String>,
    pub discovered_at: chrono::DateTime<chrono::Utc>,
    /// Phase 10: captured by the scan command after scanners run. Cleanup
    /// refuses any item without one.
    #[serde(default)]
    pub fingerprint: Option<ScanFingerprint>,
}

impl ScanItem {
    pub fn new(
        path: String,
        size: u64,
        display_name: impl Into<String>,
        category: Category,
        risk: RiskLevel,
        explanation: impl Into<String>,
        recovery: impl Into<String>,
        requires_app_closed: Option<String>,
    ) -> Self {
        // Phase 10: SHA-256 of the path (was a 128-bit FNV-style hash).
        let id = crate::safety::fingerprint::path_id(&path);
        Self {
            id,
            path,
            size,
            display_name: display_name.into(),
            category,
            risk,
            explanation: explanation.into(),
            recovery: recovery.into(),
            requires_app_closed,
            discovered_at: chrono::Utc::now(),
            fingerprint: None,
        }
    }
}

/// Phase 10: identity + content snapshot taken at scan time and re-checked
/// immediately before an item is moved to Trash. Any drift → skipped.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ScanFingerprint {
    pub is_dir: bool,
    /// Exact `st_size` for files (0 for directories).
    pub size_bytes: u64,
    /// Filesystem id (`st_dev`). None where std can't read it (Windows).
    pub dev: Option<u64>,
    /// Inode (`st_ino`). None where std can't read it (Windows).
    pub ino: Option<u64>,
    pub mtime_secs: Option<i64>,
    pub mtime_nanos: Option<u32>,
    /// Hex SHA-256 of the content, for regular files ≤ 1 MiB.
    pub sha256: Option<String>,
}

/// Which family of locations a scan walks. The frontend picks one.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum ScanMode {
    /// Fast, high-signal scanners only — browser caches, npm, temp, logs.
    Quick,
    /// All built-in scanners.
    Deep,
    /// Deep + extended personal-directory walks (future: deeper walks).
    FullSystem,
    /// Scanners that accept a user-selected folder root.
    CustomFolder,
    /// Scanners pointed at a mounted external volume.
    ExternalDrive,
}

impl Default for ScanMode {
    fn default() -> Self { ScanMode::Deep }
}

impl ScanMode {
    pub fn label(self) -> &'static str {
        match self {
            ScanMode::Quick => "Quick scan",
            ScanMode::Deep => "Deep scan",
            ScanMode::FullSystem => "Full system scan",
            ScanMode::CustomFolder => "Custom folder",
            ScanMode::ExternalDrive => "External drive",
        }
    }
}

/// Honest accounting of what the scan actually inspected vs. skipped vs.
/// couldn't reach. Satisfies the spec's "do not interpret errors as empty
/// directories" rule — if we didn't inspect something, we say so.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct CoverageReport {
    pub paths_discovered: usize,
    pub paths_inspected: usize,
    pub paths_skipped_permission: usize,
    pub paths_skipped_other: usize,
    pub bytes_accounted: u64,
    pub elapsed_ms: u64,
    pub scanners_run: Vec<String>,
    pub scanners_cancelled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ScanReport {
    /// Stable identifier for this scan — the cleanup command must receive
    /// this back so stale selections from a previous scan are rejected.
    pub session_id: String,
    pub mode: ScanMode,
    pub started_at: chrono::DateTime<chrono::Utc>,
    pub finished_at: chrono::DateTime<chrono::Utc>,
    pub items: Vec<ScanItem>,
    pub errors: Vec<ScanError>,
    pub coverage: CoverageReport,
    pub volume_total: u64,
    pub volume_free: u64,
    pub volume_used: u64,
}

impl ScanReport {
    pub fn totals_by_risk(&self, risk: RiskLevel) -> u64 {
        self.items.iter().filter(|i| i.risk == risk).map(|i| i.size).sum()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScanError {
    pub scanner: String,
    pub path: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CleanupRequest {
    /// Must match the `session_id` of the current scan report. The backend
    /// rejects the cleanup if this doesn't line up — prevents acting on a
    /// stale selection from a previous scan.
    pub session_id: String,
    pub item_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "outcome", content = "detail")]
#[serde(rename_all = "kebab-case")]
pub enum DeletionOutcome {
    MovedToTrash,
    Skipped { reason: String },
    Failed { reason: String },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeletionResult {
    pub item: ScanItem,
    pub outcome: DeletionOutcome,
    pub bytes_reclaimed: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CleanupSummary {
    pub results: Vec<DeletionResult>,
    pub total_reclaimed: u64,
    pub volume_free_after: u64,
    pub volume_used_after: u64,
}

/// Phase 11: result of a dry run — would this item pass every safety
/// check cleanup applies? `reason` explains a refusal.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PreflightVerdict {
    pub item: ScanItem,
    pub would_move: bool,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct VolumeStats {
    pub total: u64,
    pub free: u64,
    pub used: u64,
}

// ─── Phase 9: Storage explorer + large files ──────────────────────

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum StorageNodeKind {
    Directory,
    File,
    /// App bundle / media library / other package — measured whole, shown
    /// as a leaf (users think of it as one thing).
    Package,
    /// A directory on a different filesystem than the root. Not traversed,
    /// sizes 0 — reported so it isn't mistaken for an empty folder.
    MountPoint,
    /// "N smaller items" — children beyond `top_children`, rolled up.
    Aggregate,
    /// Sockets, FIFOs, devices, symlinks (never followed).
    Other,
}

/// One node of the storage tree. `apparent_bytes` is `st_size`;
/// `allocated_bytes` is what the disk actually spends (`st_blocks × 512`),
/// which is lower for sparse / compressed / cloud-evicted files. Hard links
/// count once. Totals always include everything below the node, even when
/// `children` was trimmed by depth or `top_children`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StorageNode {
    pub name: String,
    pub path: String,
    pub kind: StorageNodeKind,
    pub apparent_bytes: u64,
    pub allocated_bytes: u64,
    pub file_count: u64,
    pub dir_count: u64,
    /// True if this node or anything below it refused access, so the sizes
    /// are a lower bound.
    pub incomplete: bool,
    /// True if this directory itself could not be listed.
    pub permission_denied: bool,
    pub children: Vec<StorageNode>,
    /// Children exist but were not included because of `max_depth`.
    pub children_omitted: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct StorageTotals {
    pub apparent_bytes: u64,
    pub allocated_bytes: u64,
    pub file_count: u64,
    pub dir_count: u64,
    pub hard_links_collapsed: u64,
    pub mount_points_skipped: u64,
    pub dirs_skipped_permission: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StorageExplorerReport {
    pub generated_at: chrono::DateTime<chrono::Utc>,
    pub platform: String,
    pub root: String,
    /// Stats of the volume that hosts `root`.
    pub volume: VolumeStats,
    pub max_depth: u32,
    pub top_children: u32,
    pub tree: StorageNode,
    pub totals: StorageTotals,
    pub cancelled: bool,
    pub coverage: CoverageReport,
}

/// A selectable large-file threshold for the UI.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LargeFilePreset {
    pub label: String,
    pub bytes: u64,
}

// ─── Phase 8b: Perceptual near-duplicate images ───────────────────

/// One image in a near-duplicate group.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NearDuplicateImage {
    pub path: String,
    pub root_label: String,
    pub size_bytes: u64,
    pub width: u32,
    pub height: u32,
    /// "JPEG" | "PNG" | "GIF" | "TIFF" | "BMP"
    pub format: String,
    /// 64-bit difference hash, hex.
    pub dhash: String,
    /// Hamming distance (0–64) to the group's suggested-keep image.
    pub distance_to_keep: u32,
    pub class: DuplicateClass,
    pub reason: String,
}

/// Visually similar images. NEVER an exact-duplicate claim: content may
/// differ (re-encode, resize, edit). Recommendation only — nothing in a
/// near-duplicate group is ever auto-selectable.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NearDuplicateGroup {
    pub files: Vec<NearDuplicateImage>,
    /// Largest pairwise Hamming distance inside the group.
    pub max_distance: u32,
    /// Highest-resolution image (ties → larger file, then path).
    pub suggested_keep: usize,
    pub suggestion_reason: String,
    /// Always true. Present so the UI can't mistake this for an exact group.
    pub recommendation_only: bool,
    /// Sum of sizes of every image except the suggested keep. An upper
    /// bound on what reviewing the group could free.
    pub potential_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct NearDuplicateStats {
    /// Image files with a supported or unsupported image extension, ≥ min size.
    pub images_found: u64,
    pub decoded: u64,
    /// HEIC / HEIF / WebP / AVIF / RAW — no pure-Rust decoder bundled yet.
    pub unsupported_format: u64,
    pub decode_failed: u64,
    pub skipped_too_large: u64,
    pub skipped_cloud_placeholders: u64,
    /// Near-uniform images (blank, solid colour) whose hash carries no signal.
    pub skipped_low_detail: u64,
    pub hard_links_collapsed: u64,
    pub groups: u64,
    pub images_in_groups: u64,
    pub potential_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NearDuplicateReport {
    pub generated_at: chrono::DateTime<chrono::Utc>,
    pub platform: String,
    /// Max Hamming distance (of 64) for two images to be linked.
    pub threshold: u32,
    pub roots: Vec<DuplicateRootReport>,
    pub groups: Vec<NearDuplicateGroup>,
    pub groups_truncated: bool,
    pub stats: NearDuplicateStats,
    pub coverage: CoverageReport,
}

// ─── Phase 8a: Exact duplicate engine ─────────────────────────────

/// Same three-tier semantics as every other domain. Phase 8a never makes a
/// duplicate deletable: every copy found in a personal folder is
/// `Protected`; the engine only *recommends* which copy to keep.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum DuplicateClass {
    Protected,
    Review,
    Safe,
}

/// One physical copy (one inode) inside a duplicate group.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DuplicateFile {
    pub path: String,
    pub root_label: String,
    pub size_bytes: u64,
    pub last_modified: Option<chrono::DateTime<chrono::Utc>>,
    /// Other paths that are hard links to this same inode. Deleting one of
    /// them frees nothing, so they are never counted as extra copies.
    pub hard_link_aliases: Vec<String>,
    pub class: DuplicateClass,
    pub reason: String,
}

/// A set of ≥2 distinct inodes with byte-identical content.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DuplicateGroup {
    /// Hex SHA-256 of the content.
    pub sha256: String,
    pub size_bytes: u64,
    /// Lower-case extension shared by every member ("" if none).
    pub file_type: String,
    pub files: Vec<DuplicateFile>,
    /// size_bytes × (files.len() − 1): what removing all but one copy frees.
    pub reclaimable_bytes: u64,
    /// Index into `files` of the copy the engine would keep, if asked.
    /// Recommendation only — never auto-applied.
    pub suggested_keep: Option<usize>,
    pub suggestion_reason: String,
    /// True if stage 4 (byte-for-byte compare) ran and confirmed the group.
    pub verified_byte_equal: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DuplicateRootReport {
    pub label: String,
    pub path: String,
    /// "scanned" | "partial" | "skipped-permission" | "missing" | "cancelled"
    pub status: String,
    pub files_considered: u64,
    pub subpaths_skipped_permission: u64,
}

/// Funnel counters — how many files survived each stage.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct DuplicateStats {
    /// Regular files ≥ min size, after hard-link collapse.
    pub files_considered: u64,
    /// Stage 1: files sharing (size, type) with at least one other file.
    pub stage1_candidates: u64,
    /// Stage 2: files sharing a head+tail fingerprint.
    pub stage2_candidates: u64,
    /// Stage 3: files fully hashed.
    pub stage3_hashed: u64,
    pub bytes_hashed: u64,
    pub groups: u64,
    /// Total copies across all groups (each group contributes n).
    pub duplicate_files: u64,
    pub reclaimable_bytes: u64,
    pub hard_links_collapsed: u64,
    /// Skipped so we never force an iCloud / OneDrive download.
    pub skipped_cloud_placeholders: u64,
    pub skipped_unreadable: u64,
    /// Groups dropped by stage 4 despite matching SHA-256 (should be 0).
    pub verify_mismatches: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DuplicateReport {
    pub generated_at: chrono::DateTime<chrono::Utc>,
    pub platform: String,
    pub min_size_bytes: u64,
    pub roots: Vec<DuplicateRootReport>,
    /// Sorted by reclaimable bytes, largest first. Capped (see `groups_truncated`).
    pub groups: Vec<DuplicateGroup>,
    pub groups_truncated: bool,
    pub stats: DuplicateStats,
    pub coverage: CoverageReport,
}

// ─── Phase 7: Photos + media intelligence ─────────────────────────

/// Same three-tier semantics as every other domain enum. Phase 7 is
/// informational only: every media file found in a personal folder is
/// `Protected` (the user deletes from Finder / Explorer, never from here).
/// `Review` / `Safe` exist so the report shape matches the other domains.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum MediaClass {
    Protected,
    Review,
    Safe,
}

/// Coarse media family used for the per-type rollup.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "kebab-case")]
pub enum MediaKind {
    Photo,
    Video,
    Audio,
    Document,
}

/// One media file surfaced in a top-N list or the cloud-placeholder list.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MediaFile {
    pub path: String,
    pub file_name: String,
    pub kind: MediaKind,
    /// Canonical format label — "JPEG", "HEIC", "RAW", "MOV", "MP3", "PDF", …
    pub format: String,
    /// Apparent size (`st_size`).
    pub size_bytes: u64,
    /// Bytes actually allocated on disk (`st_blocks * 512` on Unix). Less
    /// than `size_bytes` for sparse / cloud-evicted files.
    pub allocated_bytes: u64,
    pub last_modified: Option<chrono::DateTime<chrono::Utc>>,
    /// True when the file's content is not on this disk (iCloud "Optimize
    /// Storage" / OneDrive Files-On-Demand). Opening it triggers a download.
    pub cloud_placeholder: bool,
    /// Which scan root it was found under — "Pictures", "Movies", "Downloads", …
    pub root_label: String,
    pub class: MediaClass,
    pub reason: String,
}

/// Per-kind rollup (photos / videos / audio / docs). Always contains all
/// four kinds, zero-filled, so the UI shape is stable.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MediaKindTotals {
    pub kind: MediaKind,
    pub file_count: u64,
    pub size_bytes: u64,
    pub allocated_bytes: u64,
}

/// Per-format rollup ("HEIC": 1 204 files, 3.1 GB). Sorted by size desc.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MediaFormatTotals {
    pub format: String,
    pub kind: MediaKind,
    pub file_count: u64,
    pub size_bytes: u64,
}

/// A media library package (Photos, iMovie, Final Cut, …). Its total size
/// is measured by stat-only summation; its contents are NEVER enumerated
/// as media items, classified, or opened.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MediaLibraryRecord {
    /// "photos" | "photo-booth" | "imovie" | "final-cut" | "aperture" | "tv"
    pub library_kind: String,
    pub label: String,
    pub path: String,
    pub size_bytes: u64,
    pub file_count: u64,
    /// True if any part of the package refused a stat / read_dir (macOS
    /// gates Photos libraries behind TCC). `size_bytes` is then a lower
    /// bound, never presented as the full size.
    pub size_incomplete: bool,
    /// True if the package root itself could not be opened — size unknown.
    pub permission_denied: bool,
    pub class: MediaClass,
    pub reason: String,
}

/// Status of one scan root. "scanned" | "partial" | "skipped-permission"
/// | "missing" | "cancelled".
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MediaRootReport {
    pub label: String,
    pub path: String,
    pub status: String,
    pub media_files: u64,
    pub media_bytes: u64,
    /// Sub-directories inside this root that refused access.
    pub subpaths_skipped_permission: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct MediaTotals {
    pub file_count: u64,
    /// Sum of apparent sizes, hard links counted once. Excludes libraries.
    pub size_bytes: u64,
    pub allocated_bytes: u64,
    pub protected_bytes: u64,
    pub review_bytes: u64,
    pub safe_bytes: u64,
    pub cloud_placeholder_count: u64,
    pub cloud_placeholder_bytes: u64,
    /// Sum of measured media-library package sizes (reported separately so
    /// the per-kind numbers above stay "loose files only").
    pub library_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MediaReport {
    pub generated_at: chrono::DateTime<chrono::Utc>,
    pub platform: String,
    pub roots: Vec<MediaRootReport>,
    pub libraries: Vec<MediaLibraryRecord>,
    pub by_kind: Vec<MediaKindTotals>,
    pub by_format: Vec<MediaFormatTotals>,
    /// Top 20 videos by apparent size.
    pub largest_videos: Vec<MediaFile>,
    /// Top 20 photos by apparent size.
    pub largest_photos: Vec<MediaFile>,
    /// Largest 50 cloud-only placeholders (counts + bytes for all of them
    /// are in `totals`).
    pub cloud_placeholders: Vec<MediaFile>,
    pub totals: MediaTotals,
    pub coverage: CoverageReport,
}

// ─── Phase 6: Browser data scanner ────────────────────────────────

/// Same semantic tiers as everywhere else, named for browser domain
/// clarity. Kept as a distinct enum from `WhatsAppClass` / `MessagingDataClass`
/// so the browser report's stable shape is independent.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum BrowserDataClass {
    Protected,
    Review,
    Safe,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrowserDataItem {
    pub category: String,    // "cache" | "cookies" | "history" | "passwords" | "storage" | "database" | "bookmarks" | "extensions" | "preferences" | "service-worker"
    pub label: String,
    pub path: String,
    pub size_bytes: u64,
    pub file_count: u64,
    pub last_modified: Option<chrono::DateTime<chrono::Utc>>,
    pub class: BrowserDataClass,
    pub reason: String,
    /// If this is a cookies store, we flag it so the frontend can show
    /// the "clearing may log you out" warning even for the SAFE-tier
    /// per-site cookie classification Phase 6b will add.
    pub contains_session: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrowserProfileReport {
    /// Human profile name — "Default", "Profile 1", "Guest", or the
    /// Firefox profile dir name.
    pub profile_name: String,
    pub profile_path: String,
    pub items: Vec<BrowserDataItem>,
    pub totals: BrowserTotals,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct BrowserTotals {
    pub protected_bytes: u64,
    pub review_bytes: u64,
    pub safe_bytes: u64,
    pub total_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrowserReport {
    pub browser_id: String,      // "chrome" | "safari" | "firefox" | "arc" | "brave" | "edge"
    pub browser_name: String,    // "Google Chrome" | ...
    pub is_running: bool,
    pub installed: bool,
    pub profiles: Vec<BrowserProfileReport>,
    pub roots_found: Vec<String>,
    pub roots_skipped_permission: Vec<String>,
    pub totals: BrowserTotals,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrowserDataReport {
    pub generated_at: chrono::DateTime<chrono::Utc>,
    pub platform: String,
    pub browsers: Vec<BrowserReport>,
    pub coverage: CoverageReport,
}

// ─── Phase 5b: Messaging apps (shared types) ──────────────────────

/// Reused by every messaging-app scanner (Phase 5b). Same semantics as
/// `WhatsAppClass` — kept as a separate type so the WhatsApp report's
/// stable shape doesn't change.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum MessagingDataClass {
    Protected,
    Review,
    Safe,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MessagingAppItem {
    pub category: String,
    pub label: String,
    pub path: String,
    pub size_bytes: u64,
    pub file_count: u64,
    pub last_modified: Option<chrono::DateTime<chrono::Utc>>,
    pub class: MessagingDataClass,
    pub reason: String,
}

/// Per-app report. One `MessagingAppReport` per profile in the profile
/// registry; the top-level `messaging_report` command returns `Vec<Self>`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MessagingAppReport {
    /// Stable id — "telegram", "discord", "slack", "teams", "zoom".
    pub app_id: String,
    /// User-facing name — "Telegram", "Discord", etc.
    pub app_name: String,
    pub is_running: bool,
    pub installed: bool,
    pub roots_found: Vec<String>,
    pub roots_skipped_permission: Vec<String>,
    pub items: Vec<MessagingAppItem>,
    pub totals: MessagingTotals,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct MessagingTotals {
    pub protected_bytes: u64,
    pub review_bytes: u64,
    pub safe_bytes: u64,
    pub total_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MessagingReport {
    pub generated_at: chrono::DateTime<chrono::Utc>,
    pub platform: String,
    pub apps: Vec<MessagingAppReport>,
    pub coverage: CoverageReport,
}

// ─── Phase 5: WhatsApp analyzer ───────────────────────────────────

/// Per-category classification for a WhatsApp sub-area.
///
/// Mirrors the spec's three-tier model but with explanations tuned to
/// WhatsApp: chat DBs are protected because deletion = lost history;
/// media is review because it's user content; verified disposable caches
/// are safe.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum WhatsAppClass {
    /// Chat databases, encryption keys, account data, iCloud backups.
    /// Never deletable from Mac Cleaner.
    Protected,
    /// Photos, videos, voice notes, documents. User content — surface for
    /// review but never auto-select.
    Review,
    /// Thumbnails, transient caches. Only after a strict allow-list check.
    Safe,
}

/// One sub-area of the WhatsApp footprint (e.g. "Media/Photos",
/// "ChatStorage.sqlite", "Thumbnails"). Multiple items roll up into the
/// WhatsAppReport.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WhatsAppItem {
    pub category: String,            // e.g. "database", "photos", "voice-notes"
    pub label: String,               // user-facing label
    pub path: String,                // canonical path
    pub size_bytes: u64,
    pub file_count: u64,             // 1 for a single file, N for a directory
    pub last_modified: Option<chrono::DateTime<chrono::Utc>>,
    pub class: WhatsAppClass,
    pub reason: String,              // why this class
    pub readable: bool,              // did we actually read it, or only stat
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WhatsAppReport {
    pub generated_at: chrono::DateTime<chrono::Utc>,
    /// True if WhatsApp.app is currently running — cleanup must refuse
    /// while it is.
    pub is_running: bool,
    /// Every WhatsApp root we actually found. A fresh install may only
    /// have the Container; an active user will have Group Containers and
    /// possibly Mobile Documents too.
    pub roots_found: Vec<String>,
    /// Roots we expected but couldn't read. Honours the "do not interpret
    /// errors as empty" rule — if FDA isn't granted, this is where the
    /// Group Containers path shows up.
    pub roots_skipped_permission: Vec<String>,
    pub items: Vec<WhatsAppItem>,
    pub totals_by_class: WhatsAppTotals,
    pub coverage: CoverageReport,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct WhatsAppTotals {
    pub protected_bytes: u64,
    pub review_bytes: u64,
    pub safe_bytes: u64,
    pub total_bytes: u64,
}

// ─── Phase 4: Application inventory ───────────────────────────────

/// Per-app storage breakdown. Each field is bytes under a single, known
/// location root; totals sum them without double counting (each location
/// is distinct).
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AppDataFootprint {
    pub app_support_bytes: u64,
    pub caches_bytes: u64,
    pub logs_bytes: u64,
    pub containers_bytes: u64,
    pub group_containers_bytes: u64,
    pub preferences_bytes: u64,
    /// Sum of the above.
    pub total_data_bytes: u64,
}

/// One installed application plus its full storage footprint.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApplicationRecord {
    pub bundle_id: Option<String>,
    pub display_name: String,
    pub version: Option<String>,
    pub publisher: Option<String>,
    pub install_path: String,
    /// Size of the .app bundle itself (or the Windows install dir).
    pub bundle_bytes: u64,
    pub data: AppDataFootprint,
    /// bundle_bytes + data.total_data_bytes.
    pub total_bytes: u64,
    pub is_running: bool,
    /// Which sub-locations were successfully measured. Lets the UI prove
    /// to the user we actually looked.
    pub locations_inspected: Vec<String>,
    /// Sub-locations we skipped because the OS refused. Reported, never
    /// hidden — honours the "do not interpret errors as empty" rule.
    pub locations_skipped_permission: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppInventory {
    pub generated_at: chrono::DateTime<chrono::Utc>,
    pub platform: String,
    pub applications: Vec<ApplicationRecord>,
    pub coverage: CoverageReport,
}

/// Progress event emitted while scanning.
#[derive(Debug, Clone, Serialize)]
pub struct ScanProgress {
    pub session_id: String,
    pub current_scanner: String,
    pub items_found_so_far: usize,
    pub elapsed_ms: u64,
    pub finished: bool,
}

/// The request payload the frontend sends to start a scan.
#[derive(Debug, Clone, Deserialize, Default)]
pub struct ScanRequest {
    #[serde(default)]
    pub mode: ScanMode,
    /// Required for `CustomFolder` and `ExternalDrive` modes.
    pub root: Option<String>,
    /// Phase 9: large-file threshold in bytes. Defaults to 500 MB; must be
    /// within 10 MB ..= 1 TB.
    #[serde(default)]
    pub large_file_threshold: Option<u64>,
}

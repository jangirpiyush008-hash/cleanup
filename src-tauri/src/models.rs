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
    // v4
    Installer,
    CrashReport,
    BuildArtifact,
    AppLeftover,
    Application,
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
            Category::Installer => "Installers",
            Category::CrashReport => "Crash reports",
            Category::BuildArtifact => "Build artifacts",
            Category::AppLeftover => "App leftovers",
            Category::Application => "Applications",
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

    // ─── v4: filled in centrally by `scanners::merge::finalize` ───
    /// Disk blocks actually used (`st_blocks × 512`, hard links once).
    /// None where the platform can't report it (Windows).
    #[serde(default)]
    pub allocated: Option<u64>,
    /// Newest modification time of the file, or of anything inside the
    /// folder (Unix seconds).
    #[serde(default)]
    pub modified: Option<i64>,
    #[serde(default)]
    pub file_count: Option<u64>,
    /// Something inside could not be read: sizes are a lower bound.
    #[serde(default)]
    pub incomplete: bool,
    /// Installed app this belongs to, when it can be attributed.
    #[serde(default)]
    pub app: Option<String>,
    /// Which scanner reported it, and any others that found the same path.
    #[serde(default)]
    pub scanner: String,
    #[serde(default)]
    pub also_found_by: Vec<String>,
    /// SAFE / REVIEW / PROTECTED / UNKNOWN. Unknown is never eligible.
    #[serde(default = "unclassified")]
    pub classification: SafetyClass,
    /// Would the authorization pipeline currently accept it?
    #[serde(default)]
    pub eligible: bool,
    /// Why it is not eligible.
    #[serde(default)]
    pub skip_reason: Option<String>,
}

fn unclassified() -> SafetyClass {
    SafetyClass::Unclassified
}

impl From<RiskLevel> for SafetyClass {
    fn from(r: RiskLevel) -> Self {
        match r {
            RiskLevel::SafeToClean => SafetyClass::Safe,
            RiskLevel::Review => SafetyClass::Review,
            RiskLevel::Protected => SafetyClass::Protected,
        }
    }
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
            allocated: None,
            modified: None,
            file_count: None,
            incomplete: false,
            app: None,
            scanner: String::new(),
            also_found_by: vec![],
            classification: risk.into(),
            eligible: false,
            skip_reason: None,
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
    /// v4: contents stamp of a folder, taken only where nothing should be
    /// writing to it (app bundles, build artifacts, leftovers). Any change
    /// inside → skipped.
    #[serde(default)]
    pub tree: Option<TreeStamp>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TreeStamp {
    pub files: u64,
    pub logical: u64,
    pub newest: Option<i64>,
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
    /// v3.1: Full System scans carry the storage map (every readable
    /// folder, hidden ones included). Informational only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub intelligence: Option<Box<StorageIntelligenceReport>>,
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
    /// Bytes measured immediately before each confirmed move. They sit in
    /// the Trash until it is emptied, so free space does not change yet.
    pub total_reclaimed: u64,
    /// v4: id of the operation record in History.
    #[serde(default)]
    pub operation_id: Option<String>,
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
    /// v3.1: Full System scans — speed / resource use of the storage walk.
    #[serde(default)]
    pub performance: Option<PerformanceMode>,
    /// v3.1: Full System scans — also walk other mounted local volumes.
    #[serde(default)]
    pub include_external: Option<bool>,
}

// ─── v3.1: Universal discovery + storage intelligence ─────────────
//
// The discovery engine (src/discovery) walks every location the current
// user may read, measures logical AND allocated bytes, attributes data to
// applications, and reports — honestly — what it could not read. Nothing
// here is a cleanup candidate on its own: cleanup still goes only through
// `ScanItem` + `DeletionEngine`.

/// The four-bucket safety vocabulary of the storage map and Cleanup Center.
/// `Unclassified` = ownership or safety not understood well enough to say.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[serde(rename_all = "kebab-case")]
pub enum SafetyClass {
    Safe,
    Review,
    Protected,
    Unclassified,
}

impl SafetyClass {
    pub fn label(self) -> &'static str {
        match self {
            SafetyClass::Safe => "Safe",
            SafetyClass::Review => "Review",
            SafetyClass::Protected => "Protected",
            SafetyClass::Unclassified => "Unclassified",
        }
    }
}

/// Storage-map categories. Generated from real scan results; a category
/// with no measured bytes is never shown as if data exists.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[serde(rename_all = "kebab-case")]
pub enum StorageCategory {
    SystemData,
    Applications,
    ApplicationSupport,
    Documents,
    Downloads,
    Desktop,
    Photos,
    Videos,
    Music,
    Messaging,
    Browsers,
    DeveloperData,
    ApplicationCaches,
    TemporaryFiles,
    LogsDiagnostics,
    CloudStorage,
    Archives,
    DiskImagesInstallers,
    VirtualMachines,
    Emulators,
    ExternalDrives,
    HiddenFiles,
    AppRemnants,
    Trash,
    Other,
}

impl StorageCategory {
    pub const ALL: [StorageCategory; 25] = [
        StorageCategory::SystemData,
        StorageCategory::Applications,
        StorageCategory::ApplicationSupport,
        StorageCategory::Documents,
        StorageCategory::Downloads,
        StorageCategory::Desktop,
        StorageCategory::Photos,
        StorageCategory::Videos,
        StorageCategory::Music,
        StorageCategory::Messaging,
        StorageCategory::Browsers,
        StorageCategory::DeveloperData,
        StorageCategory::ApplicationCaches,
        StorageCategory::TemporaryFiles,
        StorageCategory::LogsDiagnostics,
        StorageCategory::CloudStorage,
        StorageCategory::Archives,
        StorageCategory::DiskImagesInstallers,
        StorageCategory::VirtualMachines,
        StorageCategory::Emulators,
        StorageCategory::ExternalDrives,
        StorageCategory::HiddenFiles,
        StorageCategory::AppRemnants,
        StorageCategory::Trash,
        StorageCategory::Other,
    ];

    pub fn index(self) -> usize {
        Self::ALL.iter().position(|c| *c == self).unwrap_or(Self::ALL.len() - 1)
    }

    pub fn label(self) -> &'static str {
        match self {
            StorageCategory::SystemData => "macOS & System Data",
            StorageCategory::Applications => "Applications",
            StorageCategory::ApplicationSupport => "Application Support",
            StorageCategory::Documents => "Documents",
            StorageCategory::Downloads => "Downloads",
            StorageCategory::Desktop => "Desktop",
            StorageCategory::Photos => "Photos",
            StorageCategory::Videos => "Videos",
            StorageCategory::Music => "Music",
            StorageCategory::Messaging => "Messaging apps",
            StorageCategory::Browsers => "Browsers",
            StorageCategory::DeveloperData => "Developer data",
            StorageCategory::ApplicationCaches => "Application caches",
            StorageCategory::TemporaryFiles => "Temporary files",
            StorageCategory::LogsDiagnostics => "Logs & diagnostics",
            StorageCategory::CloudStorage => "Cloud storage",
            StorageCategory::Archives => "Archives",
            StorageCategory::DiskImagesInstallers => "Disk images & installers",
            StorageCategory::VirtualMachines => "Virtual machines",
            StorageCategory::Emulators => "Emulators & simulators",
            StorageCategory::ExternalDrives => "External drives",
            StorageCategory::HiddenFiles => "Hidden files",
            StorageCategory::AppRemnants => "Uninstalled app remnants",
            StorageCategory::Trash => "Trash",
            StorageCategory::Other => "Other & unclassified",
        }
    }
}

/// How thoroughly a location was inspected. Never collapsed into "0 bytes".
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "kebab-case")]
pub enum InspectionStatus {
    FullyInspected,
    PartiallyInspected,
    PermissionDenied,
    Unsupported,
    ExcludedForSafety,
    NotMounted,
    NotPresent,
    ScanFailed,
    Cancelled,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "kebab-case")]
pub enum DiscoveryScope {
    /// High-signal user locations (caches, logs, downloads, temp, trash).
    Quick,
    /// The user's home + applications + readable shared locations.
    #[default]
    Deep,
    /// Every readable folder of the data volume (and, on request, other
    /// mounted volumes).
    FullSystem,
    /// One user-chosen folder or drive.
    Custom,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "kebab-case")]
pub enum PerformanceMode {
    /// Few threads, short pauses between folders. Kind to older Macs and
    /// batteries.
    LowResource,
    #[default]
    Balanced,
    /// All cores.
    Thorough,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct DiscoveryRequest {
    #[serde(default)]
    pub scope: DiscoveryScope,
    /// Required for `Custom`.
    #[serde(default)]
    pub root: Option<String>,
    #[serde(default)]
    pub performance: PerformanceMode,
    /// FullSystem only: also walk other mounted local volumes.
    #[serde(default)]
    pub include_external: bool,
}

/// One mounted volume.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VolumeInfo {
    pub mount_point: String,
    pub name: String,
    pub filesystem: String,
    pub device: String,
    pub total_bytes: u64,
    /// Space available to this user (excludes purgeable space macOS may
    /// still be able to free).
    pub available_bytes: u64,
    /// What this volume itself uses (APFS volumes share one container).
    pub used_bytes: u64,
    pub is_root: bool,
    pub is_data_volume: bool,
    pub is_read_only: bool,
    pub is_local: bool,
    pub is_network: bool,
    /// Under /Volumes (macOS), /media, /mnt (Linux): an external drive,
    /// disk image or second internal disk.
    pub is_external: bool,
    pub walked: bool,
}

/// A location the scan started from, or failed to read, with its status.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LocationCoverage {
    pub path: String,
    pub label: String,
    pub status: InspectionStatus,
    pub reason: Option<String>,
    /// Would granting Full Disk Access plausibly let Mac Cleaner read it?
    pub fda_may_help: bool,
    pub logical_bytes: u64,
    pub allocated_bytes: u64,
    pub file_count: u64,
    pub dirs_denied: u64,
}

/// A measured folder (recorded down to a bounded depth, or because it is
/// large). Sizes include everything below it that could be read.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiscoveredDir {
    pub path: String,
    pub name: String,
    pub depth: u32,
    pub logical_bytes: u64,
    pub allocated_bytes: u64,
    pub file_count: u64,
    pub dir_count: u64,
    pub modified: Option<i64>,
    pub hidden: bool,
    pub category: StorageCategory,
    pub safety: SafetyClass,
    pub owner_app: Option<String>,
    pub attribution_confidence: Option<AttributionConfidence>,
    /// Something below could not be read; sizes are a lower bound.
    pub incomplete: bool,
    pub permission_denied: bool,
    pub explanation: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiscoveredFile {
    pub path: String,
    pub name: String,
    pub logical_bytes: u64,
    pub allocated_bytes: u64,
    pub modified: Option<i64>,
    pub hidden: bool,
    pub category: StorageCategory,
    pub safety: SafetyClass,
    /// iCloud / File Provider placeholder: listed but not on this disk.
    pub cloud_only: bool,
}

/// A hidden file or folder (dot-name, Finder-hidden flag, or inside a
/// hidden parent such as ~/Library), measured as one unit.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HiddenItem {
    pub path: String,
    pub name: String,
    pub is_dir: bool,
    pub logical_bytes: u64,
    pub allocated_bytes: u64,
    pub file_count: u64,
    pub modified: Option<i64>,
    pub reason_hidden: String,
    pub category: StorageCategory,
    pub safety: SafetyClass,
    pub owner_app: Option<String>,
    pub explanation: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CategoryTotal {
    pub category: StorageCategory,
    pub label: String,
    pub logical_bytes: u64,
    pub allocated_bytes: u64,
    pub file_count: u64,
    /// Allocated bytes per safety class within this category.
    pub safe_bytes: u64,
    pub review_bytes: u64,
    pub protected_bytes: u64,
    pub unclassified_bytes: u64,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[serde(rename_all = "kebab-case")]
pub enum AttributionConfidence {
    /// Folder name is the app's bundle id (or bundle-id-derived).
    High,
    /// Vendor folder with exactly one installed app from that vendor, or
    /// display-name match.
    Medium,
    /// Looks like an app's data (reverse-DNS name) but no installed app
    /// matches it.
    Low,
}

/// One folder of application data attributed to an app (or not).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppDataLocation {
    pub path: String,
    /// "Application Support", "Caches", "Containers", …
    pub kind: String,
    pub allocated_bytes: u64,
    pub logical_bytes: u64,
    pub file_count: u64,
    pub modified: Option<i64>,
    pub confidence: AttributionConfidence,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppFootprint {
    pub name: String,
    pub bundle_id: Option<String>,
    pub version: Option<String>,
    pub install_path: Option<String>,
    pub bundle_bytes: u64,
    pub support_bytes: u64,
    pub container_bytes: u64,
    pub cache_bytes: u64,
    pub log_bytes: u64,
    pub other_bytes: u64,
    pub total_bytes: u64,
    pub last_modified: Option<i64>,
    pub is_running: bool,
    pub installed: bool,
    pub locations: Vec<AppDataLocation>,
}

/// Data in a vendor folder shared by several installed apps — never split
/// between them by guesswork.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SharedAppData {
    pub vendor: String,
    pub apps: Vec<String>,
    pub locations: Vec<AppDataLocation>,
    pub allocated_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SystemDataEntry {
    pub id: String,
    pub label: String,
    pub path: String,
    pub status: InspectionStatus,
    pub logical_bytes: u64,
    pub allocated_bytes: u64,
    pub file_count: u64,
    pub modified: Option<i64>,
    pub component: String,
    pub safety: SafetyClass,
    pub cleanup: String,
    pub explanation: String,
    pub fda_may_help: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct DiscoveryCounters {
    pub files: u64,
    pub dirs: u64,
    pub logical_bytes: u64,
    pub allocated_bytes: u64,
    pub hidden_items: u64,
    pub hidden_bytes: u64,
    pub symlinks_not_followed: u64,
    pub hard_links_collapsed: u64,
    pub dirs_revisit_prevented: u64,
    pub mount_points_skipped: u64,
    pub dirs_denied: u64,
    pub entries_vanished: u64,
    pub entries_failed: u64,
    pub cloud_only_files: u64,
    pub excluded_for_safety: u64,
}

/// Live progress, sampled and emitted a few times a second.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct DiscoveryProgress {
    pub task: String,
    pub phase: String,
    pub current_dir: String,
    pub counters: DiscoveryCounters,
    pub apps_discovered: u64,
    pub locations_done: u64,
    pub locations_total: u64,
    pub elapsed_ms: u64,
    /// Only when meaningful (Full System / Custom with a known used size);
    /// never invented.
    pub eta_ms: Option<u64>,
    pub paused: bool,
    pub on_battery: Option<bool>,
    pub threads: u32,
    pub finished: bool,
}

/// One notable event for MacBot and the live log (rate-limited).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiscoveryEvent {
    /// module_started | folder_discovered | large_file_discovered |
    /// cache_discovered | protected_item_discovered | permission_denied |
    /// scan_completed
    pub kind: String,
    pub label: String,
    pub bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct OverviewTotals {
    pub capacity_bytes: u64,
    pub used_bytes: u64,
    pub available_bytes: u64,
    /// Allocated bytes Mac Cleaner actually measured.
    pub measured_bytes: u64,
    /// Used space not explained by measurement: sealed macOS volume,
    /// snapshots, other users, unreadable places. A difference, not a
    /// measurement.
    pub unmeasured_bytes: u64,
    pub safe_bytes: u64,
    pub review_bytes: u64,
    pub protected_bytes: u64,
    pub unclassified_bytes: u64,
    /// Bytes of the sealed macOS system volume (volume statistic).
    pub macos_system_volume_bytes: Option<u64>,
}

/// Allocated bytes of all measured files with one kind of extension.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileTypeTotal {
    pub kind: String,
    pub label: String,
    pub allocated_bytes: u64,
    pub file_count: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct StorageIntelligenceReport {
    #[serde(default)]
    pub file_types: Vec<FileTypeTotal>,
    pub generated_at: chrono::DateTime<chrono::Utc>,
    pub platform: String,
    pub arch: String,
    pub os_version: Option<String>,
    pub scope: DiscoveryScope,
    pub performance: PerformanceMode,
    pub threads: u32,
    pub cancelled: bool,
    /// True only when every location was fully inspected.
    pub coverage_complete: bool,
    pub elapsed_ms: u64,
    pub overview: OverviewTotals,
    pub volumes: Vec<VolumeInfo>,
    pub counters: DiscoveryCounters,
    pub categories: Vec<CategoryTotal>,
    pub locations: Vec<LocationCoverage>,
    pub denied: Vec<LocationCoverage>,
    pub denied_truncated: bool,
    pub largest_dirs: Vec<DiscoveredDir>,
    pub largest_files: Vec<DiscoveredFile>,
    pub hidden: Vec<HiddenItem>,
    pub apps: Vec<AppFootprint>,
    pub shared_app_data: Vec<SharedAppData>,
    pub unattributed: Vec<AppDataLocation>,
    pub system_data: Vec<SystemDataEntry>,
    /// Top-level folders of every walked root, for the drill-down map.
    pub roots: Vec<DiscoveredDir>,
    pub notes: Vec<String>,
}

/// One entry of a folder listing for drill-down (stat only).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FolderEntry {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    pub is_symlink: bool,
    pub hidden: bool,
    /// Files: exact. Folders: from the last storage scan if measured.
    pub logical_bytes: Option<u64>,
    pub allocated_bytes: Option<u64>,
    pub file_count: Option<u64>,
    pub modified: Option<i64>,
    pub category: StorageCategory,
    pub safety: SafetyClass,
    pub owner_app: Option<String>,
    pub kind: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FolderListing {
    pub path: String,
    pub parent: Option<String>,
    pub entries: Vec<FolderEntry>,
    pub truncated: bool,
    pub permission_denied: bool,
    pub content_private: bool,
    pub category: StorageCategory,
    pub safety: SafetyClass,
    pub explanation: String,
}

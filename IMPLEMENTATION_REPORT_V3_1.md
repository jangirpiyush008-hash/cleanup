# Mac Cleaner v3.1.0 — implementation report

**Version:** 3.1.0 (from 3.0.2) · **Bundle id / name:** unchanged (`dev.stackpicks.maccleanup`, Mac Cleaner) · **Updater key:** unchanged

This report says what was built, how it was checked, and what still needs a
real Mac. Every section separates **automated** (ran here, Linux container),
**simulated** (ran here against fixtures or a stubbed bridge) and
**real-Mac** (not yet run — pending).

## 1. Deliverables

| Spec area | Delivered | Where |
|---|---|---|
| Universal filesystem discovery engine | ✅ Parallel stat-only walker (bounded rayon pool); hidden files; allocated vs logical bytes; hard links counted once; symlinks never followed; volume boundaries respected; `(dev, ino)` revisit/cycle prevention; vanished entries tolerated; pause/resume/cancel; entry budget | `src-tauri/src/discovery/walker.rs` |
| Coverage statuses | ✅ Fully / Partially inspected, Permission denied, Unsupported, Excluded for safety, Not mounted, Not present, Scan failed, Cancelled. Reasons per denied folder (owner permissions, SIP, TCC with a Full Disk Access hint). Unread places never count as zero. | `walker.rs`, `discovery/mod.rs`, `models.rs` |
| 24 storage categories + overview | ✅ 25 categories (adds Trash). Overview: capacity, used, available, measured, **not measured** (a difference, labelled as such), Safe/Review/Protected/Unclassified bytes, sealed system volume size | `discovery/classify.rs`, `mod.rs` |
| Treemap + drill-down | ✅ Category treemap, category detail, folder browser (stat-only listing; sort, type filter, hidden toggle; private messaging/mail folders measured but never listed) | `src/views/intel.js`, `list_folder` |
| Dynamic app discovery + attribution | ✅ Apps found from bundles in `/Applications`, `~/Applications`, `/System/Applications` (no fixed list). Data folders linked by bundle id / name / alias / vendor with High/Medium/Low confidence; shared vendor folders kept separate, never split; unattributed bucket | `discovery/attribution.rs` |
| App leftovers | ✅ New `AppRemnantsScanner` (Full System only): reverse-DNS folders with no installed app, unchanged ≥30 days, ≥1 MB → **Review**, never Safe; Containers/Group Containers never offered | `scanners/app_remnants.rs` |
| System Data explorer | ✅ 30+ known components, each measured or marked unmeasurable (snapshots, purgeable) | `discovery/system_data.rs` |
| Volumes | ✅ All mounts (macOS `getmntinfo`, Linux `/proc/self/mounts`), APFS data-volume firmlink mapping, network shares listed but not walked | `discovery/volumes.rs` |
| Scan modes | ✅ Quick / Deep / Full / Custom scopes. Full System Smart Scan now ≠ Deep (adds the storage map and leftovers; the old test asserting Full == Deep was replaced by one asserting Full ⊃ Deep) | `discovery/mod.rs`, `scanners/mod.rs` |
| Real progress, pause/resume, ETA | ✅ `mc:discovery-progress` every 300 ms from live atomic counters; ETA only for Full scope, after 5 s, between 5–98 % of used bytes; otherwise none | `commands.rs` |
| Performance modes, battery aware | ✅ Low resource (1 thread + 2 ms/folder), Balanced (2–4, 2 on battery), Thorough (≤16) | `discovery/mod.rs`, `volumes.rs` |
| 4-bucket Cleanup Center | ✅ Safe / Review / Protected / Unclassified. "Select all Safe" selects Safe only; Unclassified is display-only. Uses the existing review → dry run → confirm → Trash flow unchanged | `src/views/intel.js` |
| Permission & coverage center | ✅ Per-location coverage, FDA hint, targeted re-check of one folder | `intel.js` `locationCoverage`, `system.js` |
| MacBot desktop companion | ✅ Transparent, undecorated, optionally always-on-top / all Spaces; roams the desktop only while the app is busy; reacts to real events; lasers fire once per **confirmed** Trash move and are CSS only. Capability limited to events and moving itself; `cleanup` / `cleanup_preflight` refuse any window but `main` | `src/companion.*`, `capabilities/companion.json`, `commands.rs` |
| Per-item cleanup events | ✅ `mc:cleanup-started` / `mc:cleanup-item` / `mc:cleanup-finished` from the same `DeletionEngine::move_one` path | `commands.rs` |
| Production updater | ✅ See §3 | `.github/workflows/release-mac.yml`, `scripts/*.mjs`, Settings → Updates |
| Docs | ✅ This report, `COMPATIBILITY.md`, `PRIVACY.md`, `RELEASE_NOTES.md`, `DEVELOPMENT_PROGRESS.md`, `HANDOVER.md` | repo root |

Safety core (`ProtectedPaths`, `DeletionEngine`, `CommandSafetyValidator`,
`fingerprint.rs`) is **unchanged**. The discovery engine never deletes; it
only measures and classifies. Only Smart Scan items can be cleaned, as before.

## 2. Critical fix found during the work: in-app updates were broken

v3.0.2's `latest.json` pointed every platform at the **DMG**.
`tauri-plugin-updater` on macOS can only install a gzip'd tar of the `.app`
(Tauri's `.app.tar.gz` updater artifact), so "Install" from 3.0.2 would have
failed after download. Fixed in the release workflow:

- `bundle.createUpdaterArtifacts: true`; build `--bundles app,dmg`.
- `latest.json` now points at `MacCleanup-<v>-universal.app.tar.gz` with its own signature.
- Because 3.0.2 installs already read `latest.json`, they will pick up 3.1.0 correctly once it is published (not yet tested on hardware — see §5).

## 3. Updater (release pipeline + app)

Release workflow, on a `macos-15` runner, before anything is uploaded:
1. `lipo -archs` must show **arm64 and x86_64**.
2. `LSMinimumSystemVersion` must equal `tauri.conf.json` (12.0); bundle version must equal the release version.
3. `codesign --verify` (ad-hoc).
4. The `.app.tar.gz` signature is verified with **minisign** against the public key committed in `tauri.conf.json`.
5. `latest.json` (via `scripts/write-latest-json.mjs`) adds `minimum_macos`, per-platform `sizes`, and the release notes from `RELEASE_NOTES.md`; the GitHub release body uses the same notes.
6. Without the signing secret it still ships the DMG and warns (no updater artifacts).

App (Settings → Updates): current/latest version, release date, notes,
download size, minimum macOS with a compatibility check (refuses an update
the running macOS can't run), channel (Stable), download progress,
"Signature verified" (`downloadAndInstall` only resolves after the plugin
verified it), **Restart to complete**, automatic daily check (on by default,
can be turned off), and post-restart verification that the running version
is the installed one.

## 4. Test results

### Automated (Linux container, this session)

| Suite | Before | After |
|---|---|---|
| `cargo test --lib` | 101 passed | **136 passed**, 0 failed, 0 ignored (+35: walker 13, classify 10, attribution 5, discovery 5, volumes 2, app remnants 1; two scanner-mode tests replaced with stricter ones) |
| `cargo test --release --test e2e` | 5 passed | **5 passed** |
| `cargo check` (whole crate; validates `tauri.conf.json` + capabilities) | ok | ok |
| `node --check` on every JS module | — | ok |

Walker tests include: hidden files, symlink cycles, hard links counted once,
overlapping roots, sparse files (allocated < logical), simulated and real
permission denial, missing roots, cancel, pause, entry budget, entries
vanishing mid-walk.

### Type-checked for macOS (not run)

The full crate can't be cross-compiled here (Tauri's `objc2-exception-helper`
build script needs the Apple SDK). The **macOS-only code** (`getmntinfo`
volume listing, `st_flags` hidden / dataless detection, IOKit battery FFI)
was type-checked in an isolated crate for `aarch64-apple-darwin` and
`x86_64-apple-darwin`: both clean.

### Simulated

- A real `StorageIntelligenceReport` was produced by the engine over a
  fixture home (caches, DerivedData, hidden folders, DMG, unreadable folder)
  and fed to the UI through a stubbed Tauri bridge in headless Chromium. All
  new screens rendered with **0 console/page errors**: Storage intelligence
  (setup + report + category), System Data, Hidden files, App storage
  (3 tabs), Drives, folder browser (sort/filter/hidden), Coverage, Smart
  Scan Full-system setup, Cleanup Center (4 buckets, Select all Safe), Settings.
- Two layout bugs found this way were fixed (coverage rows lost their grid;
  sub-1 % "measured" showed 0 %).

### Real Mac — pending (must run before merging to `main`)

1. `cd src-tauri && cargo test --lib` — 3.0.2 ran 121 on macOS vs 101 on Linux (20 macOS-only tests). The 35 new tests are platform-independent, so expect **156 passed** on macOS.
2. Full system Smart Scan on an Apple-silicon and an Intel Mac, with and without Full Disk Access: compare "Used" with Finder/System Settings; check *No permission* entries for `~/Library/Mail`, Safari etc. without FDA.
3. Desktop MacBot: transparency, dragging, always-on-top, all Spaces, roaming within the screen's work area, lasers only after confirmed moves.
4. Updater end-to-end: install 3.0.2, publish 3.1.0, check → download → verified → Restart to complete → post-restart toast.
5. Low resource mode on battery on an older Intel Mac.

## 5. Known limitations

- Not notarized (no Developer ID): first launch needs right-click → Open.
- Snapshots and purgeable space can't be measured without privileges; they're labelled *Not measurable*.
- Storage maps keep the largest 150k folders / 500 files / 1,500 hidden items / 3,000 denied folders; totals are always complete.
- The desktop companion roams within the monitor it's on; multi-monitor travel not implemented.
- `scripts/release-mac.sh` (local, manual) still builds DMG only; the CI workflow is the release path.
- macOS-specific behaviour (APFS firmlinks, TCC denials, battery, transparency) is **untested on hardware** in this version.

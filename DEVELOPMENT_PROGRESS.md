# Mac Cleaner — Development Progress

Living document. Each phase appends here. Nothing is marked "done" without a test or screenshot to back it up.

---

## v4.1.0 (2026-12-23, branch `claude/macbot-v4-more`)

- Added: Privacy & Security, similar-photo cleanup,
  checks while the app is closed, drive health, file type search, and a clear
  refusal on read-only disks (tested on a real read-only mount on Linux).
- The macOS parts are type-checked only, like 4.0.0.

---

## v4.0.0 — MacBot 4 (2026-12-23, branch `claude/macbot-v4`)

- Backend: authorizer, transactional engine, history with restore, protection
  rules, wider scan with overlap removal, App Manager, Developer Center,
  Performance, Maintenance, Automation, Assistant.
- Screens for all of it, on the existing design system. One selection model
  (`src/lib/sets.js`) serves scans, uninstalls, build output and duplicates.
- Bug found by a test: the duplicate review list was always empty, because it
  waited for a comparison that only happens at removal time. Fixed.
- **Not done:** no macOS run of any kind. CI for real Macs is written
  (`.github/workflows/ci.yml`) but has never started.
- Don't merge to `main` before those runs pass: a push to `main` publishes a
  release to everyone.

---

## Phase 1 — Repository & Security Audit ✅ (in progress)

**Date started:** 2026-12-15
**Branch:** `main` (clean working tree before edits)
**Rust crate:** `maccleanup` v0.2.0 (Tauri 2, edition 2021, MSRV 1.75)
**Node:** `maccleanup` v0.2.0, `@tauri-apps/cli ^2` (devDep only)
**LOC:** 2,516 Rust across 25 files · 1,146 JS (`main.js`) · 653 CSS (`styles.css`) · 20 HTML

### 1.1 What actually works (verified by reading code)

| Area | Status | Notes |
|---|---|---|
| **Safety core** — `ProtectedPaths` | ✅ Solid | Two-tier model (SUBTREES vs FOLDERS), traversal-safe via canonicalize + syntactic fallback, cross-platform deny-lists, 12 unit tests |
| **DeletionEngine** | ✅ Solid | Re-checks ProtectedPaths at delete time, symlink escape check, 10× size-mismatch skip, Trash-only (`trash` crate) |
| **CommandSafetyValidator** | ✅ Solid | Shell-metachar blocking, destructive-verb denylist, read-only allowlist. 4 unit tests. |
| **Tauri IPC surface** | ✅ Minimal & correct | 5 commands: `volume_stats`, `scan`, `is_app_running`, `cleanup`, `open_trash`, `app_meta`. Backend resolves IDs → full `ScanItem` from `SessionState` so frontend-supplied paths are never trusted. |
| **Cross-platform volume stats** | ✅ Works | `statvfs` on Unix, `GetDiskFreeSpaceExW` on Windows |
| **Process detection** | ✅ Works | `sysinfo 0.31` case-insensitive substring match |
| **Scanner trait + registry** | ✅ Works | 14 scanners registered in `all_scanners()` |
| **Running-app check per item** | ✅ Works | `ScanItem.requires_app_closed` propagates to UI |

### 1.2 Partially implemented / shallow

| Area | Gap |
|---|---|
| **`BrowserCacheScanner`** | Hits only `/Default/` profile. Misses `Profile 1`, `Profile 2`, etc. for Chrome/Edge/Brave multi-profile users. No cookie/storage/IndexedDB analysis (that's by design — needs a separate scanner per spec). |
| **`WhatsAppProtectedScanner`** | Correctly protects 3 known paths but treats WhatsApp as a single opaque blob. No breakdown into media / databases / backups / caches. No per-media analysis. **Phase 5 priority.** |
| **`DockerScanner`** | 87 LOC — likely path-based only; doesn't call `docker system df` or Docker API. No separation of active vs inactive images/containers/volumes. |
| **`LargeFilesScanner`** | Likely scans Downloads/Movies/Desktop with a fixed threshold; no custom thresholds, no application attribution, no treemap data. |
| **`EditorCacheScanner`** | Covers VS Code, Cursor, JetBrains, Sublime — but likely only `/Default/` and misses workspace-storage-id variance. |
| **Scan concurrency** | `tokio::spawn_blocking` runs ALL scanners serially inside one blocking task. No parallelism between scanners, no bounded concurrency inside a scanner, no cancellation. |
| **Scan progress** | `ScanProgress` model exists but is never emitted — frontend shows canned "Preparing…" strings only. |
| **Error reporting** | `ScanError` is collected but not surfaced per-path to the user (coverage-report spec requirement). |

### 1.3 Missing entirely (vs. spec)

| Missing | Spec section |
|---|---|
| Scan mode selector (Quick / Deep / Full System / Custom Folder / External Drive) | Filesystem discovery engine |
| **Permission manager** (Full Disk Access detection + guided setup on macOS; elevation prompts on Windows) | Phase 3 |
| **`application_inventory.rs`** — bundle-ID-driven app discovery + per-app storage breakdown | Phase 4 |
| **Messaging scanners**: Telegram, Discord, Slack, Teams, Zoom | Phase 5 |
| **`BrowserDataScanner`** — cookies/storage/IndexedDB metadata (read-only, SQLite closed-file access) | Phase 6 |
| **`PhotoLibraryScanner`** — Photos.app library awareness | Phase 7 |
| **Duplicate engine** — 5-stage: size group → partial fp → streaming SHA-256 → verify → hard-link detection | Phase 8 |
| **Near-duplicate image** (perceptual hash) | Phase 8 |
| **Storage treemap** with real volume data | Phase 9 |
| **Scan session IDs** — spec requires rejecting stale scan IDs. Current `SessionState` holds only ONE last_report; a cleanup after a 2nd scan silently uses the 2nd report. No versioning, no session ID check. |
| **SQLite persistence** for scan metadata / fingerprint cache / history / gamification | Phase 11 |
| **Gamification** (XP, levels, achievements, robot skins) | Phase 12 |
| **Robot companion UI** + spatial-interface redesign | Phase 11 |
| **Scanners for**: Yarn (dedicated), pnpm (dedicated), pip, Poetry, Gradle, Android emulator, Playwright, Python venvs, Xcode runtimes | Phase 4+ |
| **Content-based scanner** vs. folder-name-based (the "investigate broadly, classify conservatively" principle) | Phases 2, 7, 8 |

### 1.4 Security / safety risks (must address before shipping 3.0)

1. **🔴 Scan-session staleness** — `SessionState.last_report` is a single `Mutex<Option<ScanReport>>`. If user runs Scan A → modifies files → runs Scan B → selects item from the Scan A view → `cleanup()` uses Scan B's list. IDs are MD5-ish of path, so an old ID might still match a Scan B item, but that item's `size` and `discovered_at` are from Scan B. Size-mismatch check in `DeletionEngine` catches most of this, but **we need explicit scan-session IDs + reject stale selections**.

2. **🟡 `ScanItem.id` collision risk** — `md5_ish` is a 128-bit FNV-ish hash, not cryptographic. Two different paths hashing to the same ID is astronomically unlikely in practice, but if the frontend sends an item_id that happens to match a different item's hash in the current report, the wrong item is cleaned. **Fix**: use the path itself as the key (or SHA-256 of the path) and also match path-prefix at cleanup time.

3. **🟡 TOCTOU between scan and delete** — scanner reads path at T0, user clicks Clean at T1 (seconds-to-days later). An attacker-replaced file or a legitimate app-rewritten file could be trashed. Size-check helps; a **modification-time check and optional content-hash check** would harden this further.

4. **🟡 Symlink check only on `canonicalize()` success** — if `canonicalize()` fails (broken symlink, race), `is_allowed_for_deletion` falls back to `normalize()` which doesn't follow symlinks. A symlink pointing to `/System` where the target has just been deleted could potentially fall through. Needs a dedicated `symlink_metadata` check before deletion.

5. **🔴 External font loading** — `src/index.html` loads Google Fonts via `fonts.googleapis.com` + `fonts.gstatic.com`. **Spec explicitly says "fully local, no network calls"** — this violates it and must be fixed. Also a privacy leak (Google sees every launch).

6. **🟡 Tauri CSP is null** — `"csp": null` in `tauri.conf.json` disables Content Security Policy. For a local app this is survivable, but a tightened CSP would defense-in-depth against a compromised dependency injecting remote JS.

7. **🟡 `withGlobalTauri: true`** — exposes `window.__TAURI__` globally. Fine for now, but future XSS in our own frontend would give full IPC access. Move to the `@tauri-apps/api` import pattern in Phase 11.

8. **🟢 No sudo / privilege escalation** — confirmed. `CommandSafetyValidator` blocks it.

9. **🟢 No outbound HTTP** — confirmed by Cargo.toml inspection (no `reqwest`, no `hyper`, no `ureq`). **Except** the Google Fonts leak above.

10. **🟡 Tauri capabilities** — `opener:default` + `dialog:default` are broad. `opener` can open arbitrary URLs/files. For a cleaner that never needs to open random user files, this should be scoped.

### 1.5 Performance / UX bottlenecks

- `measure_size()` does a full recursive walk per scanner per path. If 10 scanners each want the size of a 100-GB folder, that's 10 walks. **Phase 2**: shared metadata cache.
- `all_scanners()` instantiates 14 Box<dyn Scanner> per `app_meta()` and per `scan()` call. Trivial cost, but inelegant.
- No cancellation — a long scan can't be stopped from the UI.
- No progress emission — scan looks frozen for 30-60 s on big drives.

### 1.6 Platform-specific gaps

**macOS:**
- No FDA (Full Disk Access) detection. Without FDA, `~/Library/Containers`, `~/Library/Safari`, `~/Library/Mail` return "permission denied" silently and the scanner just reports 0 items — which the spec explicitly forbids ("Do not interpret errors as empty directories").
- No TCC prompt handling.
- No awareness of APFS snapshots (`tmutil`).
- No iCloud placeholder detection (files with "bytes on disk = 0 but size = large").

**Windows:**
- No UAC elevation prompt for operations that need it.
- No awareness of OneDrive placeholder files.
- Firefox profiles folder is scanned as one path, not per-profile.
- Windows Store (MSIX / AppX) apps aren't discovered.

### 1.7 Frontend audit (`src/main.js` + `styles.css`)

- 1,146 LOC single JS file ("motherboard build" per header comment).
- Uses `window.__TAURI__.core.invoke` with a safety wrapper — ✅ good.
- State machine phases: `onboarding | idle | scanning | results | review | confirming | cleaning | done` — reasonable but hardcoded.
- Procedurally-generated Web Audio sound effects — nice touch, keeps bundle small.
- Dark theme hardcoded via `data-theme="dark"`, no light theme code read yet.
- **Google Fonts external link** — must remove.
- No framework, no bundler — pure HTML/CSS/JS loaded directly. Keeps the Tauri bundle small (~10 MB claimed).
- Per spec, the whole visual identity needs to be replaced (motherboard → premium robot companion). That's Phase 11.

### 1.8 Tests present

**Rust unit tests (in-tree):**
- `protected_paths.rs`: 12 tests (home protection, system protection, traversal, WhatsApp 4 variants, scanner-child-allowed 3 variants)
- `deletion.rs`: 4 tests (protected-input skipped, missing-path skipped, size-mismatch skipped, symlink-escape refused)
- `command_validator.rs`: 4 tests (dangerous blocked, metachars blocked, read-only allowed, unknown blocked)

**Baseline `cargo test --lib`**: **21 passed · 0 failed · 0 ignored** · clean compile in 54.08 s on cold cache (Opus 4.7 sandbox, 2026-12-15). Log saved to `/private/tmp/claude-501/s/896898466330/scratchpad/cargo-test-baseline.log`. This is our regression baseline — every future phase must keep it at 21+ passing before being considered done.

Test breakdown:
- `safety::protected_paths::tests` — 12 tests (home protection, system protection, traversal, WhatsApp 4 variants, scanner-child-allowed 3 variants, other-user home)
- `safety::deletion::tests` — 4 tests (protected-input skipped, missing-path skipped, size-mismatch skipped, symlink-escape refused)
- `safety::command_validator::tests` — 5 tests (dangerous blocked, metachars blocked, read-only allowed, unknown blocked, extra edge case)

**Swift tests (reference only):** 3 test files under `SwiftReference/Tests/` — not run by Rust pipeline, kept for parity reference.

**Frontend tests:** none.

**No CI test job** visible yet beyond the `ci-templates/build.yml` which is build-only.

### 1.9 Version drift found

| File | Version |
|---|---|
| `README.md` | v0.1.0 (stale) |
| `package.json` | 0.2.0 |
| `src-tauri/Cargo.toml` | 0.2.0 |
| `src-tauri/tauri.conf.json` | 0.2.0 |

**Action**: bump all to a coherent `0.3.0-alpha.1` once Phase 2 lands, update README release instructions.

---

## Phase 2+ — Realistic Execution Plan

Below is the honest scope per phase. Each phase is intended to be **one dedicated session** producing committed, tested code. Phases marked 🔴 are multi-session.

| Phase | Scope | Est. sessions |
|---|---|---|
| 2. Filesystem discovery engine (scan modes, coverage report, cancellation, shared metadata cache) | Core refactor | 🔴 **2** |
| 3. Permission manager (FDA detect on mac, elevation on Windows, Settings deep-link) | New module + UI | 1 |
| 4. Application inventory (`application_inventory.rs`, bundle-ID scan, per-app rollups) | Core new scanner | 🔴 **2** |
| 5. WhatsApp + messaging intelligence (Telegram, Discord, Slack, Teams, Zoom) | Upgrade + 5 new scanners | 🔴 **2** |
| 6. Browser data scanner (cookies, IndexedDB metadata, closed-file SQLite) | New module | 🔴 **2** |
| 7. Photo library + media (Photos.app aware, HEIC/RAW support) | New module | 1 |
| 8. Duplicate engine (5-stage, SHA-256 streaming, perceptual hash for near-dup) | Hardest core | 🔴 **3** |
| 9. Storage explorer treemap + large file intelligence | New module + UI | 🔴 **2** |
| 10. Enhanced deletion pipeline (scan-session IDs, mtime check, content-hash check, hard-link detection, mount boundary) | Safety hardening | 1 |
| 11. Complete UI redesign + robot companion | Full frontend rewrite | 🔴 **3-4** |
| 12. Gamification (SQLite persistence, XP engine, achievements, skins) | New subsystem | 🔴 **2** |
| 13. Integration + end-to-end wiring | Glue | 1 |
| 14. Testing + benchmarks + security review | Multi-day | 🔴 **2-3** |
| 15. Release prep (signing, notarization, installer) | Admin work | 1 |

**Total: ~25-30 focused sessions.** I'll do one phase per session, commit at phase end, update this doc, and push.

---

## Session log

### Session 18b (2026-12-16) — v3.1.1: updates from a read-only copy, website cache fix ✅

- **Found on the user's Mac:** 3.0.2 found v3.1.0 and downloaded and verified it, then failed with `Read-only file system (os error 30)` under `/private/var/folders/…/AppTranslocation/…`. An unsigned app opened from a download runs from macOS's read-only translocation mount, so the updater can't swap the bundle. No 3.0.2 copy can update from there; users must move it once by hand.
- **Fix (3.1.1):** `install_location.rs` detects translocated or `/Volumes/…` launches (`install_location` command). Settings → Updates explains the problem and offers **Move to Applications and reopen** (`move_to_applications`, main window only): `ditto --noqtn` into /Applications (or ~/Applications if /Applications isn't writable), any old copy at the destination goes to the Trash, then reopen and quit. Install is blocked until then, and an os error 30 during install now shows that guidance instead of the raw error. 3 new tests; macOS path type-checked for both Apple targets.
- **Website stuck on 3.0.2:** the Railway build on the release push ran before the DMG existed and cached the fallback download; the empty redeploy commit couldn't bust it (`release-tag-key` unchanged). The redeploy job now writes `RELEASE_TAG`, `MAC_URL` and a per-run `release-tag-key` into the Dockerfile. This push also bumps the key so the 3.1.0 DMG is fetched now.
- Tests (Linux): lib 136 → **139**; `cargo check` ok; settings update card rendered headless with the warning, 0 errors.

### Session 18 (2026-12-16) — v3.1.0: universal storage intelligence, Cleanup Center, desktop MacBot, updater fix ✅ (real-Mac testing pending)

Branch: `claude/v3.1-universal-discovery` (not merged: a version bump on `main` triggers a release). Full details: `IMPLEMENTATION_REPORT_V3_1.md`.

**Shipped ✅**
- Discovery engine (`src-tauri/src/discovery/`): parallel stat-only walker with hidden files, allocated bytes, hard-link dedup, symlink/cycle safety, volume boundaries, per-location coverage statuses with reasons (permissions / SIP / TCC + FDA hint), pause/resume/cancel, entry budget; classifier into 25 categories × 4 safety classes; dynamic app discovery from bundles with confidence-rated attribution (shared vendor data and unattributed buckets); System Data explorer; volumes.
- New commands: `storage_intelligence`, `pause_task`, `resume_task`, `task_paused`, `volumes_report`, `list_folder`, `companion_show`, `companion_hide`. Events: `mc:discovery-progress`, `mc:discovery-event`, `mc:cleanup-started|item|finished`.
- Full System Smart Scan ≠ Deep: runs the storage map alongside the scanners and adds `AppRemnantsScanner` (Review only).
- `cleanup` / `cleanup_preflight` now refuse any window but `main`.
- UI: Storage intelligence (overview, category treemap, category + folder drill-down), System Data, Hidden files, App storage, Drives, Cleanup Center (4 buckets), per-location coverage with re-check, speed modes, live discovery panel, per-item cleanup progress, update center, desktop MacBot (`companion.html`).
- **Updater fix:** 3.0.2's `latest.json` pointed at the DMG, which `tauri-plugin-updater` can't install on macOS. Now `.app.tar.gz` + signature, with arch / min-macOS / bundle-version / minisign checks in CI and release notes from `RELEASE_NOTES.md`.
- Versions → 3.1.0 (Cargo, tauri.conf, package*.json, Dockerfile; fallback DMG → 3.0.2).
- Docs: `COMPATIBILITY.md`, `PRIVACY.md`, `RELEASE_NOTES.md`, `IMPLEMENTATION_REPORT_V3_1.md`.

**Tests**
- Linux: `cargo test --lib` 101 → **136** (0 failed); e2e **5/5**; `cargo check` ok; `node --check` on all JS ok.
- macOS-only code type-checked for both Apple targets in an isolated crate (full cross-compile needs the Apple SDK).
- UI: all new screens rendered in headless Chromium from a real engine report via a stubbed bridge — 0 errors.

**Deferred / pending 🟡**
- Everything on real hardware: `cargo test --lib` on macOS (expect 156), Full scan with/without FDA on Apple silicon + Intel, companion window, updater 3.0.2 → 3.1.0 end-to-end.
- Multi-monitor roaming for the companion; `scripts/release-mac.sh` still DMG-only.

### Session 17d (2026-12-15) — v3.0.0 DMG published by CI ✅

- `.github/workflows/release-mac.yml` is live. On each push to main it checks whether release `v<version>` has `MacCleanup-<version>-universal.dmg`. If not, it:
  1. builds it on a GitHub Mac, ad-hoc signed;
  2. uploads the DMG and its `.sha256`;
  3. pushes an empty commit so Railway redeploys the website.
- First run failed: GitHub has retired the `macos-14` build machine. Fixed from the Mac session (`46d22f4`) by switching to `macos-15`.
- Published: `MacCleanup-3.0.0-universal.dmg`, 9.6 MB, SHA-256 `7656a6ec…bdeddeb`. Bot redeploy commit: `cd6f975`.
- Checked here:
  - Checksum OK.
  - The app's Info.plist has `CFBundleShortVersionString` 3.0.0 and bundle id `dev.stackpicks.maccleanup`.
  - The bundled `icon.icns` is byte-identical to the repo's new icon.
- Still Phase 15: Developer ID signing and notarization. Until then, first launch needs right-click → Open, or Privacy & Security → Open Anyway.

### Session 17c (2026-12-15) — Release 3.0.0 prepared (build pending on a Mac)

- Why: the website still served the v0.2.0 DMG (old UI, old icon). None of the 3.0 work had ever been packaged.
- Version `3.0.0` in package.json, package-lock.json, Cargo.toml/lock and tauri.conf.json; `rust-version` 1.77.2.
- `scripts/release-mac.sh` (macOS only):
  - Builds the universal DMG.
  - Copies it to `dist/MacCleanup-<version>-universal.dmg` and prints its SHA-256.
  - `--publish` creates GitHub release `v<version>` with the DMG.
- `Dockerfile`: `MAC_URL` points to the v3.0.0 DMG with a v0.2.0 fallback. A partial file is removed if a download fails. Checked with a stub curl: 3.0 present, 3.0 missing, both missing.
- Website:
  - Fix: `site.js` now labels the download with the newest DMG, the same choice `/download/mac` makes. Before, it used whichever file the directory listed first.
  - The "coming soon" strip hides itself once a 3.x DMG is served.
  - Checked in Chromium with no DMG, only 0.2.0, both, and only 3.0.0.
- Tests: `cargo test` 101 lib + 5 e2e passed.
- Still to do on the Mac: run `scripts/release-mac.sh --publish`, then redeploy the website. Signing and notarization remain Phase 15.

### Session 17b (2026-12-15) — App icon ✅ MacBot icon replaces the old one

- The old maroon/pink icon is replaced by MacBot: a white robot bust (happy amber eyes, "M" chest badge) on a brand-amber tile.
- Pipeline, all in `design/robot/icon/`:
  1. `render_icon.py` renders `bust.png` from `macbot.blend` in Blender: orthographic camera, transparent background.
  2. `compose.html` / `compose.cjs` lay out the tile in Playwright. The rounded tile follows Apple's 824/1024 grid → `app-icon.png`; `flat` gives a full-bleed version → `app-icon-flat.png`.
  3. `make_icons.py` (Pillow) rewrites every file in `src-tauri/icons/`:
     - macOS: `icon.png`, 32/128/256, `icon.iconset/*`, `icon.icns`.
     - Windows: `icon.ico` (16–256) and the `Square*Logo` / `StoreLogo` files, all from the full-bleed master.
- No `tauri.conf.json` change: same file names. A charcoal variant (`node compose.cjs out.png charcoal`) is kept as an alternative.
- Website: added `landing/assets/apple-touch-icon.png` (180 px). The favicon SVG (robot face) is unchanged.
- Verified:
  - The rebuilt Linux app shows the new 32×32 icon in `_NET_WM_ICON`.
  - `file` reports a valid ICNS and a 7-image ICO.
  - 16 px is still recognisable.
- The DMG shows the new icon from the next packaged build (Phase 15).

### Session 17 (2026-12-15) — Phase 14 ✅ Testing, benchmarks, security review

**Test matrix — all green:**
- Linux `cargo test`: **101 unit + 5 end-to-end, 0 failures.** The two long-standing Linux-only failures are fixed: `browser_data::build_includes_every_known_browser` and `messaging_apps::build_returns_all_profiles` now assert one entry per registry entry on every platform, and the app names only on macOS.
- `cargo check --lib --tests --examples` is clean for `aarch64-apple-darwin` and `x86_64-pc-windows-gnu`. The Windows check needs the stub `x86_64-w64-mingw32-windres` on `PATH`, alone in its own folder, so that `cc` stays the host compiler.
- `cargo clippy`: no errors. The warnings are style issues and macOS-only code that looks unused on Linux.
- `node --check` passes on every app and site module, and `brand:check` reports in sync.
- Real app under Xvfb: the Media folder picker and "Reveal in Finder" both work under the narrowed permissions; the media report runs on a chosen folder.

**Security review.** An independent read-only review covered every scanner, command, capability, the frontend escaping and the website server. I checked each finding against the code before acting on it.

Fixed:
- **Image decoding is bounded:**
  - Similar-photo decodes run on their own 4-thread pool.
  - The per-decode allocation cap went from 512 MB to 192 MB.
  - macOS ImageIO refuses sources over 150 MP before decoding (`imageio::MAX_SOURCE_PIXELS`).
- **A decoder crash no longer kills the app.** The release profile is now `panic = "unwind"`, and `decode_and_hash` wraps each decode in `catch_unwind`, so a crash on one file counts as "couldn't decode".
- **Info.plist names can't redirect the walk.** `CFBundleIdentifier` and the display name are joined onto `~/Library/...` only if `is_path_component` passes (one plain name; no `/`, `\`, `..` or NUL). A planted `.app` named `../../..` could previously make the inventory size the whole disk.
- **The Full Disk Access probe no longer opens users' databases.** It used to `File::open` Safari `History.db`, `chat.db` and Mail's `Envelope Index`. It now only *lists* `~/Library/Safari`, `Mail` and `Messages`, which macOS also gates behind Full Disk Access. **Needs a check on a real Mac.**
- **Content-reading walks (duplicates, similar photos, media):**
  - They stay on one filesystem.
  - They never enter `ProtectedPaths::is_content_off_limits`: mail, messages, keychains, cookies, Safari, contacts and calendars, `.ssh`/`.gnupg`/`.aws`, WhatsApp. This holds even when the user picks `~` as the folder; an e2e test proves `.ssh` is skipped.
  - The duplicates minimum size is clamped to at least 64 KB.
- **Symlinked roots:** the WhatsApp, browser and messaging sizing uses `lstat`, skips a symlinked root and stays on one filesystem.
- **Temporary files:**
  - The scanner used to offer the whole temp folder as one Safe item: `/tmp` itself on Linux, `%TEMP%` on Windows.
  - It now offers only entries untouched for more than 7 days and at least 1 MB (largest 200).
  - `ProtectedPaths` now refuses to delete any temp folder itself.
- **Plugin permissions follow least privilege:** `opener:allow-reveal-item-in-dir` and `dialog:allow-open` replace `opener:default` and `dialog:default`, so URL opening and save/message dialogs are gone.
- `is_app_running` ignores names shorter than 2 characters; `""` used to match every process.
- **Website server (`landing/server.js`):**
  - Streams files instead of reading whole files into memory: four parallel 120 MB downloads used ~90 MB of memory.
  - Serves only `index.html`, `assets/`, `brand/` and `downloads/`. `/server.js` and dotfiles were downloadable before and now return 404.
  - Strict root check (`ROOT + sep`).
  - Returns 400 on bad encoding or a NUL byte, and 405 on non-GET/HEAD.
  - Sends security headers: CSP, HSTS, `X-Frame-Options`, `Permissions-Policy`. The CSP needs `'wasm-unsafe-eval'` because the 3D model's decoder is WebAssembly; Playwright confirms the robot renders with no CSP errors.
- **UI:** media and "locations inspected" rows had no checkbox column but still used the checkbox grid, so long names overlapped the format label. They now have their own columns, and names wrap.

**Not changed, needs the user's decision:**
- `tauri.conf.json`: CSP now set (see follow-up below); `withGlobalTauri: true` and `hardenedRuntime: false` unchanged.
- Unknown `~/Library/Caches/*` folders of 50 MB or more, and `~/Library/Logs`, are SafeToClean.
- On macOS, `$TMPDIR` is under `/var/folders`, outside home, so the delete step refuses temp items there.

**Informational:** `reqwest`/`hyper` appear in `Cargo.lock` through `tauri` itself. No TLS crate and no app call site. The landing Dockerfile downloads installers without a checksum.

**Follow-up (user approved): app Content-Security-Policy.** `tauri.conf.json` `app.security.csp` went from `null` to:
`default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self'; img-src 'self' data: blob:; font-src 'self'; connect-src 'self' ipc: http://ipc.localhost data: blob:; object-src 'none'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'`
- **No inline styles allowed.** Views write dynamic sizes (bars, treemap tiles) as `data-css="…"`, and `applyInlineCss()` in `main.js` sets them through the CSSOM after each render, which the CSP permits. The values are numbers the views compute, never file names. `style="flex:1"` became the `.grow` class.
- `'wasm-unsafe-eval'` is needed because the 3D model's decoder is WebAssembly. It allows WebAssembly only, not JavaScript `eval`.
- **Verified:**
  - Real app (Linux WebKitGTK): IPC data, fonts, dashboard bars and the storage treemap all render.
  - Chromium with the identical policy: 0 violations, the 3D robot renders (a WebGL canvas), and Geist loads.
  - Negative test: an injected `style=` attribute and an `onerror=` handler are both blocked and reported.
- **Still open:**
  - `withGlobalTauri: true` stays. The frontend has no bundler, and `ipc.js` uses `window.__TAURI__`. With strict `script-src`, injected script can't run anyway.
  - `hardenedRuntime` is unchanged; decide at release (Phase 15, notarization).
  - The policy needs a check in macOS WKWebView on a real Mac.

**Benchmarks** (`examples/bench.rs` + `scripts/bench.sh`):
- Each operation runs in its own process.
- Cold = `drop_caches` first. Note that this VM's disk is cached by its host, so real first-run Mac numbers will be slower.
- Warm = median of 3.
- Release build, 4 cores.

Synthetic home: 620 MB, 20,765 files, 40 planted duplicate pairs. The generated pictures are too alike to measure similar-photo accuracy (299 of 300 group), so that row is timing only; accuracy is covered by the Phase 8b unit tests.

| Operation | Cold (ms) | Warm median (ms) | Peak RSS (MB) | Found | Files | Bytes |
|---|---:|---:|---:|---:|---:|---:|
| scan-quick | 12.5 | 0.7 | 3.6 | 1 | 1 | 15728640 |
| scan-deep | 12.3 | 1.5 | 3.5 | 1 | 21 | 28835840 |
| scan-folder | 274.7 | 39.0 | 3.5 | 5 | 0 | 0 |
| storage | 315.3 | 68.5 | 9.5 | 6 | 20765 | 640966656 |
| duplicates | 787.4 | 321.8 | 3.8 | 40 | 205 | 104857600 |
| near | 695.9 | 266.4 | 6.8 | 22 | 300 | 300 |
| media | 352.2 | 120.0 | 3.3 | 0 | 305 | 234581385 |
| apps | 0.6 | 0.0 | 3.0 | 0 | 0 | 0 |
| browsers | 0.2 | 0.0 | 3.0 | 0 | 0 | 0 |
| messaging | 0.2 | 0.0 | 2.9 | 0 | 0 | 0 |
| whatsapp | 39.0 | 4.2 | 3.9 | 0 | 0 | 0 |

Real container home (3 GB, ~45k files, mostly toolchains):

| Operation | Cold (ms) | Warm median (ms) | Peak RSS (MB) | Found | Files | Bytes |
|---|---:|---:|---:|---:|---:|---:|
| scan-quick | 515.4 | 6.3 | 3.5 | 1 | 1 | 142415743 |
| scan-deep | 105.0 | 7.0 | 3.6 | 1 | 4 | 144000852 |
| scan-folder | 2636.3 | 126.5 | 3.7 | 29 | 0 | 0 |
| storage | 928.5 | 134.7 | 4.1 | 13 | 45360 | 2936233984 |
| duplicates | 1370.4 | 347.0 | 4.0 | 2 | 231 | 5945418 |
| near | 1028.7 | 388.3 | 20.4 | 2 | 12 | 12 |
| media | 969.6 | 276.3 | 3.4 | 0 | 29 | 3859905 |

Takeaways:
- The main scan finishes in ~0.1–0.5 s cold and under 10 ms warm.
- The slowest step is the folder-wide large-file walk (2.6 s cold over 45k files).
- Peak memory never exceeded 21 MB.
- The cache effect is 5–80×, so a persistent hash cache (deferred since Phase 8) would only help duplicates on repeat runs. Not needed yet.

### Session 16 (2026-12-15) — Phase 13 ✅ Integration / end-to-end wiring

**Every report screen can be stopped.** Before this, only the main scan and the storage map could be cancelled; duplicates, similar photos, media, apps, WhatsApp, messaging and browsers each made a private cancel flag nobody could reach. The storage map also shared the main scan's `current_cancel` slot and cleared it when it finished, which could orphan a running scan's Stop button.
- `TaskRegistry` in `SessionState`: one cancel flag per named task (`apps`, `whatsapp`, `messaging`, `browsers`, `media`, `duplicates`, `near`, `storage`). Re-running a task stops the older run; a finishing run only removes its own entry (`Arc::ptr_eq`).
- `run_report(state, task, f)` runs every report on the blocking pool under its task. A stopped run returns `Err("cancelled")`, so **a partial report is never shown as a complete one**.
- New command `cancel_task(task) -> bool`. `cancel_scan` is unchanged and only ever touches the main scan.

**Frontend:**
- The loading card has a **Stop** button. A stopped screen says "Stopped. Nothing was changed, and no partial results are shown." with **Start again**.
- `load()` tags every run with a token, so a late result after Stop (or after a newer run) is dropped.
- **Fixed "Try again"**: it never worked on Apps/WhatsApp/Messaging/Browsers/Media/Permissions, because the button sent no `data-key`. Retry now re-runs exactly the call that failed, including the same storage-map folder.
- Large files: Stop calls `cancel_scan`; a stopped scan (`scanners_cancelled`) shows as Stopped, not as "No files over…".

**Custom folders for duplicates and media:**
- `duplicate_report`, `near_duplicate_report` and `media_report` take an optional `root`, validated exactly like a folder-scan root (`validate_scan_root`: canonical, exists, is a folder), and passed to the existing `build_with*` entry points.
- The UI has **Choose…** and **Personal folders** buttons, and the subtitle shows which folders are being read.
- Duplicates also gets a Refresh button.

**Tauri-free scan pipeline:** `commands::scan_blocking(ctx, mode, started)` holds the whole scan (parallel scanners → fingerprint every item → coverage → report). The `scan` command now just wraps it.

**End-to-end tests — `src-tauri/tests/e2e.rs` (new, its own test binary):**
1. Folder scan → large file found, Protected, fingerprinted → dry run refuses → cleanup skips → file untouched.
2. Stale session id, unknown id, or no report → selection rejected before any filesystem work.
3. A pre-cancelled scan reports `scanners_cancelled` with no items.
4. Task registry: stop by name, re-run stops the old run, an old run's finish doesn't drop the new entry.
5. (Linux only) Sandboxed `$HOME`: Quick scan finds `~/.npm` as SafeToClean → dry run passes and moves nothing → folder grows >10× → cleanup refuses it → re-scan → cleanup moves it to the **sandboxed** Trash (`$HOME/.local/share/Trash`), never deletes. macOS/Windows skip this one because their system Trash ignores `$HOME`.

Plus a unit test for `report_root`: none, a folder, a file, and a missing path.

**Verified:**
- `cargo test --lib`: 96 passed, 2 failed (the same pre-existing Linux-only `browser_data::build_includes_every_known_browser` and `messaging_apps::build_returns_all_profiles`).
- `cargo test --test e2e`: 5/5.
- `cargo check --lib --tests` is clean for `aarch64-apple-darwin` and `x86_64-pc-windows-gnu`.
- Real app under Xvfb, with 400 identical 1 MB files in `~/Pictures`:
  - Duplicates → Stop: the card switches to Stopped and the process drops to 0 % CPU.
  - Start again → 1 group, 399 MB extra, every copy Protected.
  - The storage map still works through the registry.

**Safety:** no new deletion path, no network, no new dependency. Every new code path is read-only. Folder roots are validated before any scanner sees them.

**Not done (Phase 14):** benchmark cold vs warm cache, and a security pass over every scanner. Smaller scanners (browsers, messaging, WhatsApp, apps) only check cancel between folders, so Stop drops their result immediately but the walk of the current folder finishes.

### Session 15 (2026-12-15) — Phase 12 ✅ MacBot progress (SQLite gamification)

**New dependency (approved by user):** `rusqlite 0.31` with `bundled` (SQLite compiled in; ~1–1.5 MB in the release binary; needs the C compiler Tauri builds already require). Chosen for MSRV 1.75.

**Store — `src-tauri/src/progress.rs` (new):** `progress.sqlite` in the app data folder (`~/Library/Application Support/dev.stackpicks.maccleanup/`), WAL, `PRAGMA user_version = 1`.
- Tables: `xp_events(kind, xp, day, at)`, `achievements(id, unlocked_at)`, `user_level(id=1, level, xp_total, updated_at)`, plus `activity(kind, at, summary)` — the Activity log moved here from localStorage (summaries only, never paths; capped at 500 rows).
- **Never gates functionality:** if the DB can't open, `ProgressState` is disabled, every command still works, the profile says progress isn't available.
- **XP for careful behaviour, never bytes:** finished scan 10 (+5 Deep/Full, +5 if protected data was found), dry run 15, confirmed cleanup 20 flat (+10 when a dry run of the same scan came first), taking an item back out during review 5, checking scan coverage 5. Per-kind daily caps (events still counted for achievements, XP stops). A stopped scan earns nothing.
- **Trust boundary:** scan / dry-run / cleanup XP is awarded inside those commands after the work actually happened (cleanup only when ≥1 item was moved to Trash). The webview can report only `review_trimmed` and `coverage_viewed` (allow-list).
- Levels 1–7: Newcomer 0, Explorer 60, Tidy 180, Careful 400, Thorough 750, Guardian 1250, Curator 2000.
- 10 achievements (all behaviour-based; the old byte-based "Gigabyte club" / "Spring clean" are gone): First look, Deep diver, Measure twice, Fresh start, Guardian, Second thoughts, Read the fine print, Careful hands (5 cleanups after a dry run), Regular check-up (10 scans), Good habit (scans in 4 different ISO weeks).
- Commands: `progress_status`, `progress_record(kind)`, `progress_reset` (keeps the activity log), `activity_list(limit)`, `activity_clear`. Event `mc:progress { xp, level_up, unlocked[] }`.

**Frontend:** `lib/activity.js` now reads from the backend (old `mc.activity.v1` localStorage key removed — 3.0 was never released, nothing to migrate). MacBot profile shows level name, XP bar, counts, achievements with unlock time and the XP rules. Toasts for level-ups and achievements, shown after the work's own reaction (cleanup celebration still only after the backend confirms). Settings: "MacBot progress · Reset" (two-click confirm). Sidebar "Lv n" hidden when progress is unavailable.

**Verified in the real app (fresh data folder):** onboarding → Deep scan (+15, First look + Deep diver) → review, removed one item (Second thoughts) → dry run (Measure twice) → Move to Trash (+30, level 2 Explorer toast, Fresh start) → profile 5/10, 65 XP → app restart keeps progress → reset clears XP/achievements/level, keeps 3 activity rows. DB inspected directly: no paths stored.

**Tests:** +10 (`progress::tests`: levels, unlock-once, daily cap, flat cleanup XP, level-up reporting, ISO-week habit, UI allow-list, reset keeps activity, persistence across reopen, disabled store never fails). Linux: 95 passed, same 2 pre-existing registry failures. `cargo check --lib --tests` clean for `aarch64-apple-darwin` and `x86_64-pc-windows-gnu`.

**Deferred:** robot skins (listed in the Phase 1 plan, not in the §6.6 brief); storing scan fingerprints in SQLite for incremental re-scan (the store is ready for it).

### Session 14 (2026-12-15) — Phase 11 ✅ Brand, MacBot, app + website redesign

**Shared brand kit (`brand/`, synced to `src/brand` + `landing/brand` by `npm run brand:sync`; `brand:check` fails on drift):**
- `tokens.css` — palette (ivory / warm charcoal / amber #FF8A00, glow #FFC67A, screen #0B0B0F), type, spacing, radii, motion, z-index; dark default, `[data-theme=light]`, `prefers-color-scheme`, reduced motion → 0ms.
- `components.css` — buttons, cards, badges (safe / review / protected always with a label), fields, switch, segmented control, meter, list rows, modal, toast, empty states.
- `icons.js` — ~55 original 24px stroke icons + logo mark (no emoji as icons).
- Fonts: Geist + Geist Mono variable woff2 bundled locally (OFL). Google Fonts removed from the website too.

**MacBot (3D, real model):**
- `design/robot/build_macbot.py` builds the model in Blender (separate parts: shell, visor, ears, antenna, chest badge, arms, hands, thruster) → `design/robot/macbot.blend` → `brand/robot/macbot.glb` (359 KB, meshopt). `design/robot/build.sh` is the full pipeline.
- 10 animation clips baked in the GLB: idle float, wave, scan, inspect, think, discover (duplicates), cleanup, celebrate, protect (warning), sleep.
- 10 visor expressions drawn live (`brand/robot/faces.js`): happy, excited, focused, scanning, thinking, surprised, success, warning, error, sleeping; PNG renders in `design/robot/textures/`.
- `brand/robot/robot.js` — Three.js component: state map, event map, pointer-follow head, dozes after idle, pauses off-screen/hidden, reduced motion respected, **poster fallback when WebGL is unavailable** (fixed this session: it pointed at a missing .png).
- Event mapping (app): app start → greeting; scan started → scanning; items found → discovering; large files → inspecting; duplicates → surprised; WhatsApp/protected → protect pose; review → thinking; cleanup running → cleaning; **celebrate only after the backend returns moved > 0**; failure → error; idle 2 min → sleeping.
- **Companion mode (user request):** in the app MacBot flies around the whole window while the app is busy (scan, cleanup, loading) and rests small in the top-right titlebar corner when idle. Click-through; Settings switch "MacBot roams while it works"; off with reduced motion. On the website the same robot flies to whatever you hover and reacts (download → wave, features → inspect, safety → protect pose, screenshots → excited, steps/FAQ → thinking); docks in hero + download; on phones it stays in its docks.

**Desktop app (`src/`) — rebuilt, vanilla JS (no framework):** `index.html`, `app.css`, `main.js`, `lib/` (html, fmt, ipc, activity, robot-host, sfx), `views/` (shell, home, scan, data, system). 21 screens: onboarding, dashboard, scan setup, live progress, results, review/confirm, cleaning, done, installed apps, app detail, WhatsApp, messaging, browsers, photos & media, duplicates (exact + similar), storage map (treemap + table), large files, developer, permissions, scan coverage, activity history, settings, MacBot profile (levels/achievements). All numbers come from IPC; no mock data.
- Backend: new `cleanup_preflight` command — a **real dry run** (resolves items like `cleanup`, runs `DeletionEngine::preflight`, never touches files) + test.
- Activity history is summaries only (no paths) in localStorage until the Phase 12 SQLite store. Sounds off by default.

**Website (`landing/`) — per user: information + download only; everything else is in the app.** Single page: hero (real app screenshot + live MacBot), release-status strip (3.0 shown, today's download is v0.2.0), real screenshots (results / dry run / storage map), features, safety & privacy (supported claims only), 5 steps, download, first-launch Gatekeeper help, FAQ, footer.
- **Direct download:** new server route `/download/mac` streams the newest `.dmg` in `landing/downloads/` as an attachment — the download starts on click from our domain, never GitHub. Returns a 503 "being updated" page if no build is bundled. `/api/downloads` and the Dockerfile flow unchanged.
- Windows shown as **Coming soon** only, no download (even if an .exe is bundled). iOS/Android visitors are told to open the page on a Mac.
- `server.js`: MIME types for `.woff2`, `.glb`. No third-party requests (verified in Playwright).

**Verified:**
- Real Tauri app under Xvfb: onboarding → dashboard → Smart Scan → results → select safe → review → dry run (real preflight verdicts) → confirm → items really moved to Trash (`~/.local/share/Trash`) → done screen; every sidebar screen visited.
- Website via `node landing/server.js` at 1440×900 and iPhone 13: no horizontal overflow, no console errors, no external requests; all three Download buttons trigger a direct `.dmg` download (tested with a dummy file, then removed).
- `cargo test --lib`: 85 passed, 2 failed (the same pre-existing Linux-only registry tests). `cargo check --lib --tests` clean for `aarch64-apple-darwin` and `x86_64-pc-windows-gnu`. `npm run brand:check` in sync.

**Limitations / for the dev Mac:**
- Screens were reviewed on Linux (WebKitGTK); needs a pass on macOS WebKit with real Mac data (Photos, WhatsApp, browsers).
- The released v0.2.0 is the old UI; the site says so. Ship 3.0 (Phase 15: signing/notarization) to make the screenshots and download match.
- Default window 900×640 is tight for the sidebar layout — suggest 1100×720 in `tauri.conf.json` (not changed; needs your OK).
- Windows UAC question from Phase 10 still open; no elevation is used.

### Session 13 (2026-12-16) — Phase 10 ✅ Deletion safety hardening

**Headline — closed a real hole:** the backend never enforced `RiskLevel::Protected`. Only the UI hid the delete button. `~/Downloads` is *folder*-protected (its children are deletable), so a Protected large file like `~/Downloads/installer.dmg` — and, since Phase 9, Protected large files from FullSystem / external-drive scans — would have been moved to Trash if its id reached `cleanup()`. Now refused in the engine regardless of what the frontend sends. The backend gate matches the UI's existing rule exactly (`risk !== 'protected'`), so nothing currently selectable becomes unselectable.

**Shipped (all additive — no existing check removed, order preserved):**
- 🟢 **`safety/fingerprint.rs`** — scan-time snapshot per item: `st_dev`, `st_ino`, file/dir, exact size, mtime (secs + nanos), SHA-256 for files ≤ 1 MiB. Captured in `scan()` for every item (rayon) and re-verified right before `trash::delete`:
  - **Mount boundary** — `st_dev` differs → refused ("different filesystem").
  - **Identity** — `st_ino` differs → refused ("replaced since the scan"), even if content/mtime are identical.
  - **Mtime** — files: exact match required.
  - **Content hash** — files ≤ 1 MiB: SHA-256 must match even if size and mtime were forged back.
  - **Size** — files: exact.
  - **Directories**: dev + ino + type only, **not mtime** — a live cache's directory mtime changes on every child add/remove, so an mtime rule would make every cache uncleanable. The existing 0.05×–10× drastic-size guard still applies to directories.
  - Windows: std can't read volume serial / file index on stable → dev/ino `None`; size/mtime/hash still enforced.
- 🟢 **`DeletionEngine::preflight()`** — every check, no side effects; `move_one` = preflight + trash. Order: (0) **risk gate**, (1) ProtectedPaths, (2) exists (now `lstat`), (3) canonicalize + re-check, (4) **fingerprint**, (5) size ratio, (6) `trash::delete`. `Options.require_fingerprint` (default **true**) refuses un-fingerprinted items.
- 🟢 **`ScanItem.id` = SHA-256(path)** (hex) — replaces the 128-bit FNV-style `md5_ish` (audit finding #2). `ScanItem.fingerprint: Option<ScanFingerprint>` (`#[serde(default)]`).
- 🟢 **`resolve_cleanup_items()`** (pulled out of `cleanup()`, unit-tested): session-id match (existing), **unknown ids are now an error** instead of being silently dropped, and **id ↔ path cross-check** (id must equal SHA-256(path) re-derived at cleanup time).
- 🟢 `examples/probe_preflight.rs` — **dry run**: scan → fingerprint → `preflight()` only, prints pass/refuse reasons. Never calls `move_one`, never trashes.

**NOT done — needs your decision 🔴:**
- **Per-operation UAC elevation prompt (Windows)** from the Phase 10 brief. Elevating to delete is privilege escalation, which contradicts the product promise "no sudo / no privilege escalation" (HANDOVER §1: stop and ask before breaking a promise). Everything the app cleans lives in the user's own profile and needs no elevation. Recommendation: drop it; if some future item needs admin rights, report it as Protected ("requires administrator — use Explorer").

**Deferred 🟡:**
- Symlink audit finding #4 (canonicalize-fails fallback): now covered in practice — a dangling symlink passes `lstat`, fails canonicalize → refused; and fingerprint capture uses `lstat` so a swapped-in symlink changes ino → refused.
- Content hashing of directory contents (would make scan cost unbounded) — directories rely on dev/ino + size ratio.
- Windows dev/ino via `GetFileInformationByHandle` (would need a `windows` feature) — later.
- Dev-Mac run: `cargo test --lib` (12 `protected_paths` + 4 original `deletion` tests are among the macOS-only/cross-platform set) and `cargo run --example probe_preflight deep`.

**New / modified files:**
- `src-tauri/src/safety/fingerprint.rs` **(new)** — capture/verify/path_id + 10 tests
- `src-tauri/src/safety/deletion.rs` — risk gate, `preflight`, fingerprint step, `require_fingerprint`; 4 new tests; `size_mismatch_skipped` now fingerprints its item so it still reaches (and asserts) the size check
- `src-tauri/src/safety/mod.rs` — `pub mod fingerprint`
- `src-tauri/src/models.rs` — `ScanFingerprint`, `ScanItem.fingerprint`, id via SHA-256 (removed `md5_ish`)
- `src-tauri/src/commands.rs` — fingerprint capture in `scan`, `resolve_cleanup_items` + 3 tests
- `src-tauri/examples/probe_preflight.rs` **(new)**

**Tests:** +17 new, all passing (fingerprint 10, deletion 4, cleanup resolution 3). Original 4 deletion tests still pass with unchanged assertions (one fixture gained a fingerprint).
- **Expected on macOS: 107/107** (90 + 17). Linux: **84/86** (same 2 pre-existing macOS-only registry failures). `cargo check --lib --tests --examples` clean for `aarch64-apple-darwin` and `x86_64-pc-windows-gnu`.

### Session 12 (2026-12-16) — Phase 9 ✅ Storage explorer + large files + custom roots

**Shipped:**
- 🟢 **`storage_explorer.rs`** — size tree for the treemap. Each node: `apparent_bytes` (`st_size`) **and** `allocated_bytes` (`st_blocks×512`), file/dir counts, `incomplete` / `permission_denied`, `children_omitted`. Top-N children per directory (default 12, max 100) with the remainder rolled into one `Aggregate` node; depth-limited output (default 3, max 8) — **totals always cover the full subtree**, so treemap areas are honest. Stat-only, never follows symlinks, **never crosses a mount boundary** (`st_dev`; other filesystems become 0-byte `MountPoint` leaves), hard links counted once, packages (`.app`, libraries, `.framework`, …) shown as single `Package` leaves, cancellable via `cancel_scan`, recursion guard at 256 levels.
- 🟢 **`validate_scan_root(mode, path)`** — single gate for user-supplied roots: absolute, exists, canonicalised, is a folder; `ExternalDrive` must be `/Volumes/<name>` on macOS (boot volume canonicalises to `/` and is refused), `/media|/mnt|/run/media` on Linux, a non-home drive on Windows. `scan()` now validates CustomFolder/ExternalDrive roots with it (previously the raw string was passed through unchecked).
- 🟢 **`ctx.custom_root` finally consumed.** Before this phase **CustomFolder and ExternalDrive modes selected zero scanners** (every scanner defaulted to Deep+FullSystem), so those scans returned nothing. `LargeFilesScanner` now runs in Deep / FullSystem / CustomFolder / ExternalDrive; registry test pins CustomFolder + ExternalDrive to exactly `["Large files"]`.
- 🟢 **Large-files revamp** — user threshold via `ScanRequest.large_file_threshold` (validated 10 MB ..= 1 TB, default 500 MB; `large_file_presets` command returns 100 MB / 250 MB / 500 MB / 1 GB / 5 GB / 10 GB). Recursive walk (was top-level only) with `same_file_system(true)`, symlinks not followed, packages reported whole, `.Trash` skipped, **one item per inode** (extra hard-link names noted as "(+N hard links)"), per-root "N sub-folders could not be read" errors, a vanished user-chosen root is an error not silence, list capped at 100. Roots per mode: Deep = Downloads/Movies/Desktop, FullSystem = whole home, Custom/External = the chosen root.
- 🟢 **Every large file stays Protected in every mode.** The old code would have made non-personal paths (e.g. an external drive) `Review` = selectable for Trash. Deliberately not enabled until Phase 10's mount-boundary + mtime re-checks exist.
- 🟢 **Phase 2 addendum closed**: explicit `is_cancelled()` checks in `LargeFilesScanner` (per entry) and `AppCacheScanner` (per app).
- 🟢 **Commands**: `storage_explorer(root?, max_depth?, top_children?)`, `large_file_presets()`. `ScanContext::with_large_file_threshold()` builder (existing `ScanContext::new` signature unchanged).
- 🟢 `examples/probe_storage.rs` — `cargo run --release --example probe_storage [root] [threshold_MB]`.

**Live run (Linux container, `probe_storage / 100`):** 218,756 files / 36,418 dirs in **9.1 s** (release); 22.63 GB allocated vs 22.08 GB apparent; **10 mount points skipped** (`/proc`, `/sys`, `/dev`, …) and **547 hard links collapsed**; large-file pass 0.5 s. This run caught a real bug — Cargo hard-links `target/debug/X` ↔ `target/debug/deps/X` and the first large-file version listed both — fixed + regression test.

**Deferred 🟡:**
- **Dev-Mac live probe** — `cargo run --release --example probe_storage` (home) and `… probe_storage /Volumes/<drive> 1024` for an external disk.
- Treemap **layout** (squarify) is a frontend concern → Phase 11; this phase ships the data.
- Windows `allocated_bytes` ≈ apparent (needs `GetCompressedFileSizeW`); Windows mount-boundary detection relies on walkdir's `same_file_system` for large files, explorer has none on Windows yet.
- `Review` tier for large files on external drives → after Phase 10.
- Other scanners still ignore CustomFolder/ExternalDrive by design (they target fixed app/system locations). Duplicates / near-duplicates / media could accept `ctx.custom_root` via their existing `build_with*` entry points when the UI wants it.

**New / modified files:**
- `src-tauri/src/scanners/storage_explorer.rs` **(new)** — explorer + `validate_scan_root` + 6 tests
- `src-tauri/src/scanners/large_files.rs` — rewritten (threshold, modes, recursion, packages, hard links, cancellation) + 7 tests
- `src-tauri/src/scanners/app_cache.rs` — cancellation check
- `src-tauri/src/scanners/context.rs` — `large_file_threshold` field + builder
- `src-tauri/src/scanners/mod.rs` — module + `custom_folder_and_external_drive_run_large_files_only` test
- `src-tauri/src/models.rs` — `StorageNodeKind`, `StorageNode`, `StorageTotals`, `StorageExplorerReport`, `LargeFilePreset`; `ScanRequest.large_file_threshold`
- `src-tauri/src/commands.rs`, `lib.rs` — root/threshold validation in `scan`, 2 new commands
- `src-tauri/examples/probe_storage.rs` **(new)**

**Tests:** +14 new, all passing (explorer: totals through trimming/depth, hard links/symlinks/sparse allocation, packages as leaves, cancellation, root validation, option clamping; large files: custom root + recursion + threshold + all Protected, packages whole, hard links once, cancellation, vanished root reported, threshold/presets, Quick has no roots; registry: custom modes run Large files only).
- **Expected on macOS: 90/90** (76 + 14). Linux: **68/70** (same 2 pre-existing macOS-only failures). `cargo check --lib --tests --examples` clean for `aarch64-apple-darwin` and `x86_64-pc-windows-gnu`.

### Session 11 (2026-12-16) — Phase 8c ✅ HEIC/HEIF/WebP/AVIF/RAW via macOS ImageIO (+ Windows build fix)

**Shipped:**
- 🟢 **`platform/imageio.rs` (macOS only)** — raw FFI to ImageIO / CoreGraphics / CoreFoundation, **no new crates**. `CGImageSourceCreateThumbnailAtIndex` with `FromImageAlways` (decode the real image, never a stale embedded preview), `WithTransform` (EXIF orientation applied), `MaxPixelSize = 512` (memory bounded regardless of source size), `ShouldCache = false`. Thumbnail is drawn into an RGBX bitmap context we own, copied into an `image::RgbImage`, and hashed by **the same `dhash()`** as JPEG/PNG. Original dimensions come from `kCGImagePropertyPixelWidth/Height`, swapped for EXIF orientations 5–8. Every CF/CG object is released by an RAII guard; every pointer null-checked.
- 🟢 **Near-duplicate engine now covers iPhone photos on macOS**: HEIC, HEIF, WebP, AVIF and camera RAW go through ImageIO; JPEG/PNG/GIF/TIFF/BMP stay on the tested pure-Rust path (so if the native path misbehaves, only the newly-supported formats can be affected — they'd show as `decode_failed`). `can_decode(format)` is the single gate; on Windows/Linux those formats remain `unsupported_format`.
- 🟢 **EXIF orientation applied on the Rust path too** (`ImageDecoder::orientation` + `DynamicImage::apply_orientation`, image 0.25.5) — a rotated JPEG export now matches its HEIC original. Closes the 8b orientation deferral.
- 🟢 **Fixed pre-existing Windows compile break (separate commit)** — Phase 3's `platform/permissions.rs` uses `Win32::Security` + `Win32::System::Threading`, but those `windows` crate features were never enabled, so `cargo check --target x86_64-pc-windows-gnu` failed since Phase 3. Added `Win32_Security` + `Win32_System_Threading` features (no new crate).

**Verification (Linux cloud session — no Mac attached):**
- Linux: 54/56 — all near-duplicate tests pass incl. new `can_decode_matches_platform`; same 2 pre-existing macOS-only registry failures.
- **`cargo check --lib --tests --examples --target aarch64-apple-darwin`: clean** — the ImageIO FFI and the macOS-only HEIC test type-check against the real macOS std. (C build scripts stubbed for check only; nothing linked.)
- **`cargo check --lib --tests --examples --target x86_64-pc-windows-gnu`: clean** (after the features fix).
- ⚠️ **The ImageIO path has NOT executed yet.** FFI symbols and link names can only be proven at link + run time on a Mac. The macOS-only test `heic_decoded_via_imageio_and_grouped_with_png_source` does that: it uses `/usr/bin/sips` to export a generated PNG as HEIC, asserts ImageIO returns original dims (1600×1200) with a ≤512 px thumbnail, and that the HEIC groups with its PNG source but not with an unrelated image. **Run `cargo test --lib heic` on the Mac first.**

**Deferred 🟡:**
- Dev-Mac live probes for Phases 7–8c.
- Exact-duplicate engine unaffected (byte-level, format-agnostic).
- Live Photos `.MOV` pairing and HEIC burst metadata — out of scope.

**New / modified files:**
- `src-tauri/src/platform/imageio.rs` **(new, macOS-only)**
- `src-tauri/src/platform/mod.rs` — `#[cfg(target_os = "macos")] pub mod imageio`
- `src-tauri/src/scanners/near_duplicates.rs` — native path, `can_decode`, orientation, platform-aware tests (+2: `heic_decoded_via_imageio…` macOS-only, `can_decode_matches_platform`)
- `src-tauri/Cargo.toml` — `windows` features `Win32_Security`, `Win32_System_Threading` (separate commit)

**Tests:** **Expected on macOS: 76/76** (74 + 2). Linux 54/56 (1 of the 2 new tests is macOS-only).

### Session 10 (2026-12-16) — Phase 8b ✅ Perceptual near-duplicate images

**Shipped:**
- 🟢 **`near_duplicates.rs`** — 64-bit dHash (decode → grey → area-average to 9×8 → horizontal gradient bits). Two images link when Hamming distance ≤ threshold (default 8/64, command arg clamped to 16) **and** aspect ratios agree within 10 %. Groups = connected components (union-find). Rayon-parallel decode; pairwise compare is O(n²) popcount (~0.2 s per 20k images).
- 🟢 **Recommendation-only, never exact**: every image `Protected`, every group `recommendation_only: true`, no `ScanItem`s, not in `all_scanners()`. Exact-copy claims come only from `duplicates.rs` (SHA-256) — regression test proves a re-encoded pair is grouped here and **not** by the exact engine.
- 🟢 **Keep suggestion** = highest resolution (ties → larger file, then path), labelled "Suggestion only". Per-image `distance_to_keep`, per-group `max_distance` (exposes union-find chaining), `potential_bytes` = everything except the keep.
- 🟢 **Honest coverage**: `images_found`, `decoded`, `unsupported_format` (HEIC/HEIF/WebP/AVIF/RAW), `decode_failed`, `skipped_too_large` (> 100 MB), `skipped_cloud_placeholders`, `skipped_low_detail` (hash popcount ≤ 2 or ≥ 62 — blank/solid images would otherwise chain unrelated pictures), `hard_links_collapsed`.
- 🟢 **Bounded decoding** — `image::Limits`: 20 000 px max side, 512 MB max alloc; pure-Rust decoders only.
- 🟢 Same walker guarantees as 8a: libraries/.app/node_modules/.git/.Trash never entered, symlinks not followed, placeholders never opened. Roots: Pictures, Downloads, Desktop, Documents; min size 32 KB.
- 🟢 **`near_duplicate_report(threshold?)` Tauri command** + `examples/probe_near_duplicates.rs`.
- **New dep**: `image = "0.25"`, `default-features = false`, features `jpeg png gif tiff bmp`, **locked at 0.25.5** (MSRV 1.70; 0.25.10 needs 1.88). Measured release-binary cost ≈ **+0.76 MB** (standalone LTO/strip build: 1.06 MB vs 0.30 MB) — under the 2 MB ask-first threshold. +10 transitive crates (zune-jpeg, jpeg-decoder, gif, tiff, weezl, …).
- `img_hash` **not** used: last release 2021, pins `image 0.23` (would add a second image stack). dHash is ~20 LOC in-tree.

**Deferred 🟡:**
- **HEIC/HEIF (the default iPhone format) is not analysed yet** — no pure-Rust decoder. Counted as `unsupported_format`. Options for later: macOS ImageIO via `objc2` (no new decoder, native), or `libheif` (C dep — ask first). WebP dropped too: every `image-webp ≥ 0.2.1` needs Rust 1.80.1 (Tauri already needs 1.77.2); revisit when MSRV is bumped.
- **Dev-Mac live probe not run** (Linux session). `cargo run --release --example probe_near_duplicates`.
- EXIF orientation not applied — a rotated copy of the same photo won't match (dHash isn't rotation-invariant). Conservative: misses, never false-matches.
- Persistent hash cache (SQLite, Phase 11/12) — every run re-decodes.
- **Pre-existing MSRV drift**: `Cargo.toml` says `rust-version = "1.75"` but locked `tauri 2.11.5` already requires 1.77.2. Not changed here; decide at release (Phase 15).

**New / modified files:**
- `src-tauri/Cargo.toml` / `Cargo.lock` — `image 0.25.5` (5 decoders)
- `src-tauri/src/models.rs` — `NearDuplicateImage`, `NearDuplicateGroup`, `NearDuplicateStats`, `NearDuplicateReport` (new `Phase 8b` section)
- `src-tauri/src/scanners/near_duplicates.rs` **(new)** — engine + 6 unit tests
- `src-tauri/src/scanners/photo_library.rs` — `classify_extension` → `pub(crate)` (no behaviour change)
- `src-tauri/src/scanners/mod.rs`, `commands.rs`, `lib.rs` — module + command
- `src-tauri/examples/probe_near_duplicates.rs` **(new)**

**Tests:** +6 new, all passing — re-encoded + resized copies grouped (keep = highest-res, unrelated image excluded); **near-duplicate never flagged as exact** (exact engine returns no group for the same pair); different images not grouped; unsupported/corrupt/blank counted, blank images don't group; placeholders + hard links + library packages skipped; dHash stable and resize-invariant.
- Measured margins on the test fixtures: re-encode / resize = 0 bits, different scene = 26, unrelated = 52 (threshold 8).
- **Expected on macOS: 74/74** (68 + 6). Not run on a Mac.
- **Linux: 53/55** — same 2 pre-existing macOS-only registry failures.
- Synthetic smoke run: original 3000×2000 JPEG + WhatsApp-style 1500×1000 re-save + blurred PNG edit + burst shot → one group (max distance 2), keep = original; unrelated fractal not grouped; HEIC counted unsupported.

### Session 9 (2026-12-16) — Phase 8a ✅ Exact duplicate engine

**Shipped:**
- 🟢 **`duplicates.rs` — 5-stage pipeline per spec**: (1) group by `(size, extension)`; (2) SHA-256 of first 64 KB + last 64 KB (whole file if ≤ 128 KB); (3) full streaming SHA-256, 64 KB buffer, never loads a whole file, rayon-parallel per bucket, rejects files whose length changed mid-hash; (4) optional byte-for-byte verify after SHA match (`DupOptions.verify_bytes`, on in tests, off by default); (5) hard-link detection via `(st_dev, st_ino)` up front — links collapse to one candidate, listed as `hard_link_aliases`, never counted as reclaimable.
- 🟢 **Roots**: Downloads, Desktop, Documents, Pictures, Movies (Videos on Windows/Linux), Music. Default min size 1 MB (command arg `min_size_bytes`). Overlapping roots de-duplicated by path.
- 🟢 **Never forces a cloud download** — iCloud/OneDrive placeholders (Phase 7 detection, now `pub(crate)` in `photo_library.rs`) are skipped before any `open()`.
- 🟢 **Never enters** Photos/iMovie/Final Cut/Aperture/TV library packages, `.app`, `node_modules`, `.git`, `.Trash`. Symlinks never followed.
- 🟢 **Safety**: every copy `DuplicateClass::Protected`; no `ScanItem`s; not in `all_scanners()`. `suggested_keep` = oldest copy outside Downloads/Desktop (ties → shortest path), labelled "Suggestion only … You decide."
- 🟢 **Funnel stats** in `DuplicateStats` (considered → stage1 → stage2 → stage3, bytes hashed, hard links collapsed, placeholders skipped, unreadable, verify mismatches). Groups sorted by reclaimable bytes, capped at 500 (`groups_truncated`).
- 🟢 **`duplicate_report(min_size_bytes?)` Tauri command** + `examples/probe_duplicates.rs` (`cargo run --release --example probe_duplicates [min_MB]`).
- New dep: `sha2 = "0.10"` (RustCrypto, MIT/Apache, small; 0.10 chosen over 0.11 to keep MSRV 1.75).

**Deferred 🟡:**
- **Dev-Mac live probe not run** (Linux cloud session again). Run `cargo run --release --example probe_duplicates` — expect macOS TCC prompts / `skipped-permission` for Desktop/Documents/Downloads if Terminal lacks access.
- **Persistent fingerprint cache** (incremental re-scan) — needs SQLite, lands with Phase 11/12.
- **Phase 8b** — perceptual near-duplicates (`image` + `img_hash`), recommendation-only.
- Cancellation is honoured between files and inside full hashing, but `duplicate_report` creates its own cancel flag (same as other report commands) — wiring to `cancel_scan` belongs to Phase 13.
- Same content with different extensions is intentionally not grouped (spec stage 1 keys on type).

**New / modified files:**
- `src-tauri/Cargo.toml` — `sha2 = "0.10"`
- `src-tauri/src/models.rs` — `DuplicateClass`, `DuplicateFile`, `DuplicateGroup`, `DuplicateRootReport`, `DuplicateStats`, `DuplicateReport` (new `Phase 8a` section)
- `src-tauri/src/scanners/duplicates.rs` **(new)** — engine + 9 unit tests
- `src-tauri/src/scanners/photo_library.rs` — `library_kind`, `is_skipped_dir`, `file_stat`, `FileStat` → `pub(crate)` (no behaviour change)
- `src-tauri/src/scanners/mod.rs`, `commands.rs`, `lib.rs` — module + `duplicate_report` command
- `src-tauri/examples/probe_duplicates.rs` **(new)**

**Tests:** +9 new, all passing — same name different content NOT duplicates; different names same content ARE duplicates (3 copies, verified, reclaimable = 2×size); same head+tail different middle split by full hash; hard links counted once (+ alias attached when a real copy exists); cloud placeholders never opened; every copy Protected + keep-suggestion avoids Downloads; min-size + file-type respected; overlapping roots don't self-duplicate + missing root reported; library packages never entered.
- **Expected on macOS: 68/68** (59 + 9). Not run on a Mac.
- **Linux: 47/49** — same 2 pre-existing macOS-only registry failures noted in Session 8.
- Synthetic smoke run (Linux): 109 MB hashed in 2.1 s (debug build); hard link collapsed; keep-suggestion chose `Documents/Projects` over `Downloads`.

### Session 8 (2026-12-16) — Phase 7 ✅ Photos + media intelligence

**Shipped (macOS + Windows code paths; verified on Linux CI-equivalent — see Tests):**
- 🟢 **`photo_library.rs`** — read-only, stat-only media analyzer over `~/Pictures`, `~/Movies` (`~/Videos` on Windows/Linux), `~/Downloads`. Never opens a media file, never decodes, no thumbnails, no EXIF. Type from extension only.
- 🟢 **Formats**: JPEG, PNG, HEIC, HEIF, TIFF, WebP, GIF, BMP, AVIF, RAW (DNG/CR2/CR3/NEF/ARW/RAF/ORF/RW2/… 20 extensions → one "RAW" bucket), MP4, M4V, MOV, MKV, AVI, WebM, AVCHD, 3GP, WMV, FLV, MPEG, MP3, M4A, AAC, WAV, AIFF, FLAC, Ogg/Opus, WMA, CAF, PDF, PSD, EPUB.
- 🟢 **Rollups**: per-kind (photo / video / audio / document — always all 4, zero-filled), per-format (sorted by size), per-root. Apparent (`st_size`) vs on-disk (`st_blocks*512`) bytes reported side by side.
- 🟢 **Top 20 largest videos + top 20 largest photos** (bounded buffer, deterministic tie-break by path).
- 🟢 **Cloud-only placeholders** — macOS `SF_DATALESS` flag, else `st_size > 0 && st_blocks == 0` excluding `UF_COMPRESSED` (decmpfs files can legitimately show 0 blocks). Windows: OneDrive `OFFLINE` / `RECALL_ON_OPEN` / `RECALL_ON_DATA_ACCESS` attributes. Count + bytes for all, largest 50 listed.
- 🟢 **Library packages never traversed for content** — `*.photoslibrary`, `*.migratedphotolibrary`, `Photo Booth Library`, `*.imovielibrary`, `*.fcpbundle`, `*.aplibrary`, `*.tvlibrary`. Walker calls `skip_current_dir()`; package size comes from a separate stat-only byte sum and is reported as one `MediaLibraryRecord`. Nothing inside a library becomes a `MediaFile` or counts toward per-kind totals (`totals.library_bytes` is separate).
- 🟢 **Honest coverage** — root status `scanned | partial | skipped-permission | missing | cancelled`; per-root denied sub-dir count. A library whose root refuses access (Photos TCC) is `permission_denied: true` with size unknown; one with inner denials is `size_incomplete: true` (lower bound). Uses its own measuring walk because `measure_size()` silently returns 0 for unreadable dirs.
- 🟢 **Safety**: every `MediaFile` / `MediaLibraryRecord` is `MediaClass::Protected`. No `ScanItem`s produced, not in `all_scanners()` — informational only, user acts in Finder. Symlinks never followed; hard links counted once via `(st_dev, st_ino)` when `nlink > 1`. Skips `.app` bundles, `node_modules`, `.git`, `.Trash`. Cancellation honoured per entry; progress emitted every 5 000 files.
- 🟢 **`media_report` Tauri command** registered.

**Deferred 🟡:**
- **Live probe on the dev Mac not yet run** — this session ran in a Linux cloud container (no Mac attached). Run `cargo run --example probe_photos` from `src-tauri/` and paste the output into the next session entry. Expect Photos library to show `permission denied` unless Terminal has Photos/FDA access.
- `ctx.custom_root` not consumed — `build_with_roots()` is public so Phase 9 can wire CustomFolder / ExternalDrive to it.
- Windows `allocated_bytes` is approximated (size, or 0 for placeholders); exact allocation needs `GetCompressedFileSizeW` per file.
- Audio/doc top-N lists, screenshot/screen-recording detection, per-year breakdown — not in spec, not built.

**New / modified files:**
- `src-tauri/src/models.rs` — `MediaClass`, `MediaKind`, `MediaFile`, `MediaKindTotals`, `MediaFormatTotals`, `MediaLibraryRecord`, `MediaRootReport`, `MediaTotals`, `MediaReport` (new `Phase 7` section above Phase 6)
- `src-tauri/src/scanners/photo_library.rs` **(new)** — analyzer + 7 unit tests
- `src-tauri/src/scanners/mod.rs` — `pub mod photo_library`
- `src-tauri/src/commands.rs` — `media_report` command
- `src-tauri/src/lib.rs` — registered command
- `src-tauri/examples/probe_photos.rs` **(new)** — live printer (roots, libraries, by-kind, by-format, top videos/photos, placeholders, coverage)

**Tests:** +7 new, all passing — library measured-but-never-traversed, totals sum (kinds = formats = roots = classes), placeholder heuristic (pure fn incl. dataless + compressed), sparse HEIC flagged as placeholder, every item Protected + top lists capped at 20, missing root reported (not empty), symlinks not followed + hard links counted once.
- **Expected on macOS: 59/59** (52 baseline + 7). Not run on a Mac this session.
- **Linux container: 38/40** — 38 includes all 7 new tests. The 2 failures are **pre-existing** and macOS-only by design: `browser_data::build_includes_every_known_browser` and `messaging_apps::build_returns_all_profiles` assert the macOS registries are populated, but those registries are `&[]` on non-macOS. They will also fail on Windows test runs → gate them with `#[cfg(target_os = "macos")]` (or assert per-platform) in Phase 14. 14 macOS-only tests aren't compiled on Linux, hence 40 not 59.
- macOS (`st_flags`) and Windows (`file_attributes`) `file_stat` branches type-checked against `aarch64-apple-darwin` and `x86_64-pc-windows-gnu` std.

### Session 7 (2026-12-16) — Phase 6 ✅ Browser data scanner

**Shipped (macOS):**
- 🟢 **7 browsers supported**: Chrome, Brave, Edge, Arc, Dia, Firefox, Safari. Each has its own `BrowserSpec` in the registry; adding a new Chromium-derived browser = one more entry.
- 🟢 **Multi-profile discovery** — Chromium browsers enumerate `Default`, `Profile 1..N`, `Guest Profile` dynamically. Firefox walks `Profiles/*.default*`. Safari uses a single implicit profile. **On your Mac: 12 Arc profiles detected and reported separately.**
- 🟢 **Classification per spec** — Passwords (`Login Data`, `logins.json`, `key4.db`) always Protected and **never opened or inspected**. Cookies always Protected with a `contains_session: true` flag so the UI shows "clearing may sign you out". History, Bookmarks, Favicons, Extensions, Local Storage, IndexedDB, Session Storage, Service Worker metadata, Web Data (autofill), Preferences → Protected. Chromium Cache / Code Cache / GPUCache / Media Cache / Service Worker CacheStorage / Crashpad → Safe.
- 🟢 **Honest root reporting** — three states on `BrowserReport`:
  - `installed: true` + non-empty profiles → confirmed present and measured
  - `installed: false` + empty `roots_skipped_permission` → genuinely not installed
  - `installed: false` + non-empty `roots_skipped_permission` → **unknown**, user needs to grant FDA
  No silent "0 bytes" ever claimed when permission was refused.
- 🟢 **Running-state detection** per browser. **Arc detected as running on live probe**; cleanup would be blocked.
- 🟢 **Per-profile totals + browser-wide rollup** — `BrowserReport.totals` is the sum of its `BrowserProfileReport.totals`. Verified by `browser_totals_match_sum_of_profile_totals` test.
- 🟢 **Verified live on your Mac** with `cargo run --example probe_browser`:
  - **Arc**: 12 profiles, 839 MB total (688 MB Protected + 151 MB Safe).
  - Profile 8 alone: 171 MB Extensions + 64 MB Service Worker cache (Safe).
  - Chrome / Brave / Edge show `roots_skipped_permission` (modern macOS TCC gating their Application Support subdirs for third-party apps). Correctly labelled "unverified — grant FDA", not "not installed" or "empty".
  - Firefox / Dia / Safari: honestly reported.

**Deliberately deferred (Phase 6b):**
- **Per-cookie expired-vs-active analysis** — would need `rusqlite` to open Cookies files read-only (Chromium) / `cookies.sqlite` (Firefox) / `.binarycookies` parsing (Safari). Spec default is "Expired cookies: Review", but this requires opening the files which we currently don't. Until Phase 6b, the Cookies file stays Protected as a whole with the `contains_session` flag — strictly safer than exposing cookies as a cleanup target before we can tell expired from live.
- **Cookie first-party / third-party distinction** — same reason.
- **Downloads folder** — intentionally not scanned by this module. Already covered by `LargeFilesScanner` as Protected personal data.

**New / modified files:**
- `src-tauri/src/models.rs` — `BrowserDataClass`, `BrowserDataItem`, `BrowserProfileReport`, `BrowserReport`, `BrowserDataReport`, `BrowserTotals`
- `src-tauri/src/scanners/browser_data.rs` **(new, 440 LOC)** — 7-browser registry with shared `CHROMIUM_PROFILE_PATHS`, Firefox + Safari custom tables, multi-profile discovery, 7 unit tests
- `src-tauri/src/scanners/mod.rs` — `pub mod browser_data`
- `src-tauri/src/commands.rs` — `browser_data_report` Tauri command
- `src-tauri/src/lib.rs` — registered command
- `src-tauri/examples/probe_browser.rs` **(new)** — per-browser / per-profile live printer with permission-aware labels

**Tests:** 52/52 passing (45 baseline + 7 new: every browser in registry, per-profile totals sum, browser totals match profile sum, passwords+cookies always Protected, cookies carry session flag, history/bookmarks/extensions/preferences never Safe, installed→at-least-one-profile).

### Session 6 (2026-12-16) — Phase 5b ✅ Messaging apps (Telegram/Discord/Slack/Teams/Zoom)

**Shipped (macOS):**
- 🟢 **Profile-driven analyzer** — one `build()` function iterates a registry of 5 `Profile` structs. Each profile declares its data roots + per-sub-path classifications. Adding a new messaging app = adding one `Profile` entry; no new code.
- 🟢 **Shared `ELECTRON_STANDARD` rule-set** for the Chromium-engine caches that every Electron app ships (`Cache`, `Code Cache`, `GPUCache`, `blob_storage`, `Service Worker/CacheStorage`, `Crashpad`) plus the always-Protected session paths (`Local Storage`, `Session Storage`, `IndexedDB`, `Cookies`, `Preferences`). Reused by Discord, Slack. Teams & Zoom use custom tables because their layouts differ.
- 🟢 **Both install channels covered** where apps ship two ways:
  - Telegram: App Store (`ru.keepcoder.Telegram` Container) AND standalone desktop (`~/Library/Application Support/Telegram Desktop`)
  - Slack: App Store (`com.tinyspeck.slackmacgap` Container) AND standalone download
  - Teams: "Classic" (`~/Library/Application Support/Microsoft/Teams`) AND new Teams 2024 (`~/Library/Group Containers/UBF8T346G9.com.microsoft.teams`)
- 🟢 **Minimal glob support** (`expand_glob`) handles `*` segments without pulling in the full `glob` crate. Needed for Telegram's `account-*/postbox/db` pattern. Prunes non-existent intermediate paths.
- 🟢 **Honest root reporting** — same `roots_found` vs. `roots_skipped_permission` pattern as WhatsApp analyzer. New Teams Group Container needs FDA; honestly reported as skipped, not silently empty.
- 🟢 **Installation + running state detection** — `installed` true iff at least one root was readable; `is_running` requires `installed` + process-name match.
- 🟢 **Verified live on your Mac**: Teams correctly detected (142 MB total, 139 MB of it safe-to-clean JS/HTTP cache), Zoom detected (9 MB with custom virtual backgrounds surfaced as Review). Telegram/Discord/Slack correctly "not installed".

**Classification rules (shared across all 5 apps):**
- PROTECTED: databases, session storage, cookies, preferences, IndexedDB
- REVIEW: downloaded media, recordings, custom virtual backgrounds (Zoom)
- SAFE: Chromium caches (Cache / Code Cache / GPUCache / blob_storage / Service Worker caches), crash reports, Teams WebView2 cache, Zoom default backgrounds, Zoom auto-updater files, logs

**New / modified files:**
- `src-tauri/src/models.rs` — `MessagingDataClass`, `MessagingAppItem`, `MessagingAppReport`, `MessagingTotals`, `MessagingReport`
- `src-tauri/src/scanners/messaging_apps.rs` **(new, 490 LOC)** — profile registry + 5 app profiles + minimal glob + 6 unit tests
- `src-tauri/src/scanners/mod.rs` — `pub mod messaging_apps`
- `src-tauri/src/commands.rs` — `messaging_report` Tauri command
- `src-tauri/src/lib.rs` — registered command
- `src-tauri/examples/probe_messaging.rs` **(new)** — per-app live printer

**Tests:** 45/45 passing (39 baseline + 6 new: all profiles present, totals sum, database/session/preferences never Safe, found vs skipped disjoint, installed implies roots_found, glob expansion).

**Deferrals:**
- **Windows messaging app profiles** — Discord lives at `%APPDATA%\discord`, Slack at `%APPDATA%\Slack`, Teams at `%APPDATA%\Microsoft\Teams`, Telegram at `%APPDATA%\Telegram Desktop`, Zoom at `%APPDATA%\Zoom`. Same ELECTRON_STANDARD rules apply with a Windows path variant. Lands with Phase 4b when Windows side is done.
- **Per-chat / per-workspace breakdown** inside Discord/Slack/Teams — same reasoning as Phase 5a's deferred per-chat WhatsApp breakdown: would require opening local databases, deliberately skipped.

### Session 5 (2026-12-15) — Phase 5a ✅ WhatsApp analyzer

**Shipped (macOS):**
- 🟢 **Deep per-category breakdown** replaces the single opaque "WhatsApp protected" blob. The existing `WhatsAppProtectedScanner` is kept intact per spec — `whatsapp_analyzer.rs` is a parallel read-only module giving a structured view.
- 🟢 **3 known WhatsApp data roots probed independently:**
  - A: `~/Library/Group Containers/group.net.whatsapp.WhatsApp.shared` (chats + media + caches)
  - B: `~/Library/Containers/net.whatsapp.WhatsApp` (app sandbox state + caches + logs)
  - C: `~/Library/Mobile Documents/57T9237FN3~net~whatsapp~WhatsApp` (iCloud backup archives)
- 🟢 **Honest classification per sub-area:**
  - PROTECTED: `ChatStorage.sqlite` + `-wal`/`-shm`, `ChatSearchv*.sqlite`, `Contacts.sqlite`, local Backups folder, iCloud backup archives, catch-all app-state inside the Container
  - REVIEW: `Message/Media/*` (user photos/videos/docs), `Message/Animated/*` (stickers/GIFs)
  - SAFE: `Message/Thumbnails/*` (regenerable), shared `Caches/` + `tmp/`, Container `Caches/` + `Logs/`
- 🟢 **Honest root reporting** — `roots_found` vs. `roots_skipped_permission`. If FDA isn't granted, the Group Containers root ends up in skipped, not silently classified as "0 bytes". Satisfies spec's "do not interpret errors as empty directories" rule.
- 🟢 **Running-state propagation** — `is_running` flag on the report. The Phase 11 UI can use this to grey out the Clean button when WhatsApp is open.
- 🟢 **Read-only, no DB inspection** — never opens SQLite, never touches encryption keys, never reads message content. Only `stat`s the filesystem and classifies by filename + location. Spec requirement.
- 🟢 **Three regression-guard tests**: totals sum consistently; items with category `database` or `backup` can never be Safe; `roots_found` and `roots_skipped_permission` are mutually exclusive.
- 🟢 **Verified live on your Mac**: WhatsApp **running = true**; 2/3 roots accessible without FDA; **29.4 GB iCloud backup archive discovered** and correctly tagged Protected. The Group Containers root was honestly reported as `skipped_permission` instead of silently missing — exactly what the spec requires.

**New / modified files:**
- `src-tauri/src/models.rs` — `WhatsAppClass`, `WhatsAppItem`, `WhatsAppReport`, `WhatsAppTotals`
- `src-tauri/src/scanners/whatsapp_analyzer.rs` **(new, 390 LOC)** — 3 root analyzers, 4 unit tests
- `src-tauri/src/scanners/mod.rs` — `pub mod whatsapp_analyzer`
- `src-tauri/src/commands.rs` — `whatsapp_report` Tauri command
- `src-tauri/src/lib.rs` — registered command
- `src-tauri/examples/probe_whatsapp.rs` **(new)** — live-probe utility

**Tests:** 39/39 passing (35 baseline + 4 new WhatsApp). Clean compile in 11 s.

**Deferrals:**
- **Messaging app profiles** (Telegram, Discord, Slack, Teams, Zoom) → Phase 5b next session. Reusable `MessagingProfile` trait with per-app instances.
- **Media browser** (per-file listing with preview, filter by largest/oldest/duplicate) → lands with Phase 7 (photo/media intelligence) and Phase 11 (UI).
- **Per-chat breakdown** (which conversation uses most storage) → requires opening ChatStorage.sqlite read-only. Deliberately out of scope for Phase 5a — spec says never inspect message content. A future enhancement could compute per-`chat_id` sizes from the `Media/` subdirectory names (which encode chat IDs) without opening the DB.

### Session 4 (2026-12-15) — Phase 4a ✅ Application inventory (macOS)

**Shipped (macOS):**
- 🟢 **Dynamic discovery** — walks `/Applications`, `/System/Applications`, and `~/Applications` up to 2 levels deep, collecting every `.app` bundle. **66 apps found on dev Mac in 2.1 s.**
- 🟢 **Bundle-ID / version / publisher extraction** via the `plist` crate (handles both binary and XML Info.plist). Pulls `CFBundleIdentifier`, `CFBundleDisplayName` → `CFBundleName`, `CFBundleShortVersionString` → `CFBundleVersion`, `NSHumanReadableCopyright`.
- 🟢 **Per-app storage footprint across 6 standard locations:**
  - `~/Library/Application Support/{bundle_id | display_name}`
  - `~/Library/Caches/{bundle_id | display_name}`
  - `~/Library/Logs/{bundle_id | display_name}`
  - `~/Library/Containers/{bundle_id}` (sandboxed apps)
  - `~/Library/Group Containers/group.{bundle_id suffix match}`
  - `~/Library/Preferences/{bundle_id}.plist`
- 🟢 **No double-counting** — each location root is distinct; `sum_matching_dirs` returns on first match to avoid bundle_id + display_name double-attribution. Verified by `app_total_equals_bundle_plus_data` and `data_footprint_sums_consistently` tests.
- 🟢 **Running-state integration** — `is_running` populated via existing `platform::is_app_running`.
- 🟢 **Honest inspected vs. skipped reporting** — `locations_inspected` and `locations_skipped_permission` per app. Permission denials increment the global coverage counter.
- 🟢 **Parallelised** — per-app footprint built via `rayon::par_iter`.
- 🟢 **Verified live** — ran `cargo run --example probe_inventory` on this Mac. Top finding: **Claude Desktop at 15 GB (14.2 GB app data)** — exactly the signal the spec wants. Google Chrome / WhatsApp / iTerm2 show `data=0 MB` because their data lives at vendor-keyed paths (`Google/Chrome/`) or FDA-gated sandbox Containers — that's honest reporting, and Phase 5 (WhatsApp analyzer) + Phase 6 (browser data scanner) will handle the vendor-specific patterns.

**Dependencies added:** `plist 1.7` (binary + XML Info.plist parsing).

**New / modified files:**
- `src-tauri/Cargo.toml` — + `plist = "1.7"`
- `src-tauri/src/models.rs` — `AppDataFootprint`, `ApplicationRecord`, `AppInventory`
- `src-tauri/src/scanners/application_inventory.rs` **(new, 330 LOC)** — discovery, Info.plist parsing, per-app footprint, 4 unit tests
- `src-tauri/src/scanners/mod.rs` — `pub mod application_inventory`
- `src-tauri/src/commands.rs` — `app_inventory` Tauri command
- `src-tauri/src/lib.rs` — registered command
- `src-tauri/examples/probe_inventory.rs` **(new)** — top-20 apps-by-footprint printer for session verification

**Tests:** 35/35 passing (31 baseline + 4 new: coverage, Apple-app discovery, total = bundle + data, data footprint sum consistency). Clean compile in 11 s.

**Deferrals:**
- **Windows discovery** — reads the uninstall registry (`HKLM\Software\Microsoft\Windows\CurrentVersion\Uninstall` + `HKCU\...` + 32-bit WoW64 variant) and MSIX app packages. Lands as Phase 4b in the next session.
- **Vendor-specific data paths** (Chrome at `~/Library/Application Support/Google/Chrome`, Firefox profiles, Slack per-workspace storage, etc.) — intentionally not embedded here. The specialist scanners in Phases 5/6 own these.
- **Cross-app shared framework dedup** — if two apps share a framework (e.g. an Electron runtime), the framework is currently counted inside each app's bundle size. Rare in practice; revisit in Phase 4c if the inventory ever shows obviously inflated totals.

### Session 3 (2026-12-15) — Phase 3 ✅ Permission manager

**Shipped:**
- 🟢 **macOS FDA probe** — reads a known-FDA-gated file (`~/Library/Safari/History.db`, falling back to Mail/Messages/MobileSync) and interprets `PermissionDenied` as `Denied`, successful open as `Granted`, every candidate missing as `Unknown`. Never claims Denied when we can't actually tell — satisfies the spec's "do not interpret errors as empty" principle.
- 🟢 **No TCC manipulation** — the module never reads/writes `~/Library/Application Support/com.apple.TCC/TCC.db`, never shells `tccutil`, never requests admin. Verified by inspection of `permissions.rs`.
- 🟢 **Deep-links** — exposes `x-apple.systempreferences:` URLs for Full Disk Access and Removable Volumes panes; `permission_open_settings` command opens them via `open` (macOS) / `cmd /C start` (Windows). User does the actual granting in the native UI.
- 🟢 **Honest relaunch requirement** — macOS FDA grant doesn't take effect until the app restarts. `Permission.requires_relaunch = true` surfaces this to the UI.
- 🟢 **Windows elevation query** — `GetTokenInformation(TokenElevation)` via `windows` crate. Reports current status honestly; recommends NOT running elevated, defers per-operation elevation to Phase 10.
- 🟢 **Live probe verified on real Mac** — ran `cargo run --example probe_live` against this machine; FDA correctly reports "Not granted" for the unsigned dev binary (expected — dev build isn't on the FDA whitelist).

**New / modified files:**
- `src-tauri/src/platform/permissions.rs` **(new, 275 LOC)** — `PermissionStatus`, `Permission`, `PermissionReport`, `probe_all`, platform-specific `probe_macos` / `probe_windows`, 4 unit tests
- `src-tauri/src/platform/mod.rs` — `pub mod permissions`
- `src-tauri/src/commands.rs` — `permission_report`, `permission_open_settings` commands + cross-platform `open_url`
- `src-tauri/src/lib.rs` — registered both commands in the invoke handler
- `src/main.js` — `state.permissions` field, `check-permissions` action, composite action `open-permission-settings:<id>` handled ahead of the switch
- `src-tauri/examples/probe_live.rs` **(new)** — tiny CLI to run the probe against the host machine; used in-session to prove the FDA probe works end-to-end

**Tests:** 31/31 passing (27 baseline + 4 new permission tests). Clean compile in 7 s on the delta.

**What this unlocks for later phases:**
- Scanners can now decide "run only if `probe_all()` says FDA is Granted" to avoid silent empty-result scans (Phase 4+ can opt into this).
- The Phase 11 UI redesign has real `PermissionReport` data to render a proper permission center.
- Phase 10 (deletion safety hardening) can refuse cleanup of FDA-gated paths when FDA is Denied, with a clear "enable FDA first" message.

### Session 2 (2026-12-15) — Phase 2 ✅ Filesystem discovery & coverage engine

**Shipped:**
- 🟢 **Scan-session IDs** — every scan gets a UUID; `cleanup` rejects selections from a different session. Pulls part of the Phase 10 safety fix forward since it's a one-line win while touching the scan command anyway.
- 🟢 **Scan modes** — `Quick | Deep | FullSystem | CustomFolder | ExternalDrive` with mode-aware scanner registry (`scanners_for_mode`). Quick runs only 4 fast/high-signal scanners (npm, browser, temp, logs).
- 🟢 **Shared size cache** — `ctx.measured_size(&path)` caches per-scan. A 100-GB folder measured twice by two scanners is walked once.
- 🟢 **Coverage report** — `paths_discovered / paths_inspected / paths_skipped_permission / paths_skipped_other / bytes_accounted / elapsed_ms / scanners_run / scanners_cancelled` returned on every scan. Satisfies the spec's "do not interpret errors as empty directories" rule.
- 🟢 **Cancellation** — `cancel_scan` Tauri command flips an `Arc<AtomicBool>` the context reads. In-flight scanners complete the current path then return what they have.
- 🟢 **Bounded parallelism** — scanners run via `rayon::par_iter` inside one `spawn_blocking` instead of sequentially. 14 scanners → N-core utilization.
- 🟢 **Live progress events** — `mc:scan-progress` Tauri event with `{session_id, current_scanner, items_found_so_far, elapsed_ms, finished}`. Frontend subscribes and updates the scanning view in real time instead of showing canned "Preparing…".
- 🟢 **🔴→🟢 Google Fonts leak removed** — `src/index.html` no longer loads `fonts.googleapis.com` / `fonts.gstatic.com`. CSS already had `system-ui` / `sans-serif` / `monospace` fallbacks, so the app renders with the system font stack. Phase 11 will bundle local WOFF2.

**New / modified files:**
- `src-tauri/Cargo.toml` — added `rayon 1.10`, `uuid 1` (v4 feature)
- `src-tauri/src/models.rs` — `ScanMode`, `CoverageReport`, `ScanRequest`, `session_id` on `ScanReport` and `CleanupRequest`, richer `ScanProgress`
- `src-tauri/src/scanners/context.rs` **(new, 165 LOC)** — `ScanContext` + 3 unit tests
- `src-tauri/src/scanners/mod.rs` — new trait signature, `scanners_for_mode`, 3 unit tests
- All 14 scanner files — `fn scan(&self, ctx: &ScanContext)`, `ctx.measured_size()` replaces direct `measure_size()`, 4 scanners (`npm_cache`, `browser_cache`, `temp_files`, `logs`) opt into Quick mode via `runs_in`
- `src-tauri/src/commands.rs` — rewritten `scan` with mode + session_id + cancel + progress events, new `cancel_scan` command, `cleanup` now enforces `session_id` match
- `src-tauri/src/lib.rs` — registered `cancel_scan` in invoke handler
- `src/main.js` — `scanMode` + `scanRoot` + `scanLive` state, `cancel-scan` action, Tauri event listener (`wireScanProgress`), cleanup payload includes `session_id`
- `src/index.html` — stripped Google Fonts CDN links

**Tests:** 27/27 passing (21 baseline + 3 context + 3 mode registry). Baseline tests all still green. Clean compile in 12s on the delta.

**Known limitations (deferred to later phases):**
- `CustomFolder` / `ExternalDrive` modes validate the `root` arg and route it into the `ScanContext`, but **no scanner yet reads `ctx.custom_root`**. Phase 9 (storage explorer) is the first scanner to use it.
- Frontend doesn't yet have a scan-mode selector UI or a cancel button. Added state fields + action handlers so Phase 11 UI can wire them directly without re-touching this logic.
- Scanner-internal cancellation is coarse — a scanner only honours `ctx.is_cancelled()` if it has an obvious loop. Most 14 scanners are single-path reads, so they complete in sub-second; coarse cancellation is fine for Phase 2. Phase 2 addendum: add explicit `is_cancelled()` checks inside `LargeFilesScanner` and `AppCacheScanner` where multi-path loops exist. Flagged for Phase 9.

### Session 1 (2026-12-15) — Phase 1
- ✅ Cloned repo to `/Users/piyushjangir/Documents/MacCleaner-work/cleanup`
- ✅ Read all critical safety modules (`protected_paths`, `deletion`, `command_validator`)
- ✅ Read IPC surface, models, platform, scanner registry, 2 representative scanners
- ✅ Audited frontend `main.js`, `index.html`, `styles.css` structure
- ✅ Catalogued 25 Rust files, 2,516 LOC
- ✅ Identified 10 security/safety issues, 10 missing scanners, 8 performance/UX gaps
- ✅ Baseline `cargo test --lib`: **21/21 passing** in 54.08 s
- ✅ Created `DEVELOPMENT_PROGRESS.md` (this file)

### Changed files (session 1)
- (new) `DEVELOPMENT_PROGRESS.md`

No source code touched this session. **Phase 1 is an audit-only phase per the spec.**

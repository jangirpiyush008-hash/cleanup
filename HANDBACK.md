# Mac Cleaner 3.0 — Handback for release (Phase 15)

**Date:** 2026-12-15
**Last commit on main before this file:** `72d0e1d` — Phase 14: app Content-Security-Policy
**Total phases shipped since handover:** all of 7–14 (8 phases, in 12 commits: 7, 8a, 8b, 8c, 9, 10, 11a+b, 11c, 12, 13, 14 ×2), plus a Windows build fix
**Current test count:**
- Linux: **101/101 unit + 5/5 end-to-end passing.**
- The lib has 123 `#[test]` in total. The other 22 are macOS- or Windows-only and **have not run yet**; they compile for both targets.
- **Run `cargo test` on the Mac first** (see "What Phase 15 needs").

Every session since the handover ran in a **Linux cloud container**. macOS-specific code compiles for `aarch64-apple-darwin` but has never executed. Details are per phase in `DEVELOPMENT_PROGRESS.md` (sessions 10–17).

## Phases completed since handover
- **Phase 7 — photos + media intelligence:** `media_report` covers Pictures, Movies and Downloads. Photo libraries are measured, never opened. Informational only; everything Protected.
- **Phase 8a — exact duplicates:** size → head/tail → SHA-256 → byte-for-byte. Keep-suggestion only; every copy Protected.
- **Phase 8b — similar photos:** perceptual dHash with the `image` crate. Recommendation only.
- **Phase 8c — HEIC/HEIF/WebP/AVIF/RAW** via macOS ImageIO (FFI; never executed yet).
- **Windows build fix:** `windows-rs` features used by Phase 3.
- **Phase 9 — storage explorer + large files + custom roots:** treemap data, large-file scanner, validated Folder / External-drive scan roots.
- **Phase 10 — deletion safety hardening:**
  - The scan fingerprints every item (dev/ino, size, mtime, SHA-256 for files up to 1 MiB), and cleanup re-checks it.
  - `ScanItem.id` = SHA-256(path), cross-checked at cleanup.
  - A real dry run (`cleanup_preflight`).
- **Phase 11a+b — redesign of the desktop app:**
  - Brand kit and bundled fonts.
  - 3D MacBot (Blender → GLB → Three.js), which roams the app window while it works.
  - All 21 screens wired to real IPC. No mock data.
- **Phase 11c — website:** information plus a direct Mac download from `/download/mac`, never GitHub. Windows is "coming soon". The same MacBot roams the page.
- **Phase 12 — MacBot progress:**
  - SQLite (`rusqlite` bundled, user-approved).
  - XP only for careful actions (scan, dry run, review, confirmed cleanup), never for bytes deleted.
  - Levels 1–7 and 10 achievements; nothing is ever gated.
  - The activity log moved from localStorage to SQLite. Counts only, no paths.
- **Phase 13 — integration:**
  - Every report screen can be stopped (`cancel_task`) and restarted.
  - "Try again" fixed.
  - Custom folders for duplicates and media.
  - Tauri-free `scan_blocking` pipeline.
  - `tests/e2e.rs`: scan → dry run → Trash, in a sandboxed home.
- **Phase 14 — testing, benchmarks, security review:**
  - All Linux tests green.
  - The independent review's findings were fixed: bounded image decoding; no opening of users' databases; credential folders off-limits to content scanners; temp folders never deleted whole; least-privilege capabilities; hardened website server.
  - Strict app CSP (user-approved).
  - Cold/warm benchmarks via `scripts/bench.sh`.

## New scanners / modules shipped
Under `src-tauri/src/`:
- `scanners/photo_library.rs` — media report (Phase 7)
- `scanners/duplicates.rs` — exact duplicates (8a)
- `scanners/near_duplicates.rs` — similar photos (8b)
- `platform/imageio.rs` — macOS ImageIO thumbnails for HEIC/WebP/AVIF/RAW (8c)
- `scanners/storage_explorer.rs` — size tree and scan-root validation (9)
- `safety/fingerprint.rs` — capture/verify scan fingerprints and `path_id` (10)
- `progress.rs` — SQLite XP, levels, achievements, activity log (12)

Also new:
- `src-tauri/tests/e2e.rs` (13–14)
- Examples: `probe_photos`, `probe_duplicates`, `probe_near_duplicates`, `probe_storage`, `probe_preflight`, `bench`
- `scripts/bench.sh`
- Frontend:
  - `brand/`, synced to `src/brand` and `landing/brand` by `npm run brand:sync`
  - the rewritten `src/` app (`main.js`, `lib/*`, `views/*`)
  - `landing/`

Heavily modified (append-only, nothing renamed): `commands.rs`, `models.rs`, `safety/protected_paths.rs`, `safety/deletion.rs`, `scanners/large_files.rs`, `scanners/temp_files.rs`.

## New Tauri commands
13 commands at handover → 25 now. New:
- `cleanup_preflight` — real dry run (Phase 10/11)
- `cancel_task(task)` — stop one report screen (13)
- `media_report(root?)` (7, root in 13)
- `duplicate_report(min_size_bytes?, root?)` (8a, root in 13)
- `near_duplicate_report(threshold?, root?)` (8b, root in 13)
- `storage_explorer(root?, max_depth?, top_children?)` (9)
- `large_file_presets` (9)
- `progress_status`, `progress_record(kind)`, `progress_reset`, `activity_list(limit?)`, `activity_clear` (12)

Changed: `scan` now takes `large_file_threshold`, runs through `scan_blocking`, and awards XP. `cleanup` awards XP only after a confirmed move to Trash.

## Known regressions / open issues
- **No tests removed.** Two tests were changed: `browser_data::build_includes_every_known_browser` and `messaging_apps::build_returns_all_profiles` used to fail on non-Mac. They now check app names only on macOS and the entry count everywhere.
- **No TODO / FIXME left in the code** (`grep` is clean).
- **Never executed — macOS-only code paths:**
  - ImageIO FFI (`platform/imageio.rs`)
  - the Full Disk Access probe (now lists `~/Library/Safari`, `Mail`, `Messages` instead of opening their databases)
  - the app CSP in WKWebView
  - macOS registries in the browser, messaging and app-inventory scanners
- **Temporary files on macOS:** `$TMPDIR` is under `/var/folders`, outside home, so the delete step refuses those items (this predates the handover). Allowing it would widen what can be deleted, so it's left for your decision.
- **Classification policy, not changed (your call):** unknown `~/Library/Caches/*` folders of 50 MB or more, and all of `~/Library/Logs`, are SafeToClean. More conservative would be Review.
- **Intentionally not done:** Windows per-operation UAC elevation (Phase 10 brief). It contradicts "no sudo / no privilege escalation". Recommendation: drop it.
- **MSRV drift:** `Cargo.toml` says `rust-version = "1.75"`, but the locked `tauri 2.11.5` needs 1.77.2. Bump at release.
- `withGlobalTauri: true` stays (the frontend has no bundler). The strict CSP blocks injected script.
- **Release profile is now `panic = "unwind"`** (was `abort`), so a crash inside an image decoder on a crafted file is caught. Binary size cost is small; check it in the release build.
- **Window size:** a suggestion to change `tauri.conf.json` from 900×640 to 1100×720 was never approved, so nothing changed. The redesign is most comfortable at ≥1100 px wide.

## Dev-Mac live-probe snapshot
**Not available.** No session since the handover had a Mac; every probe ran on Linux only, and those outputs are in `DEVELOPMENT_PROGRESS.md`. Run these from `src-tauri/` on the Mac, in this order, and keep the output:

```bash
cargo test                                   # expect 123 lib + 5 e2e; the 22 macOS-only tests run for the first time
cargo test --lib heic                        # proves the ImageIO FFI (uses /usr/bin/sips)
cargo run --release --example probe_live
cargo run --release --example probe_inventory
cargo run --release --example probe_whatsapp
cargo run --release --example probe_messaging
cargo run --release --example probe_browser
cargo run --release --example probe_photos
cargo run --release --example probe_duplicates
cargo run --release --example probe_near_duplicates
cargo run --release --example probe_storage
cargo run --release --example probe_preflight deep   # dry run only, never trashes
sudo ../scripts/bench.sh "$HOME"            # cold runs need `purge`; without sudo you get warm runs only
```

Expect `skipped-permission` / TCC prompts for Desktop, Documents and Downloads unless Terminal has Full Disk Access. Linux reference (container home, 3 GB, ~45k files): the full scan takes 0.1–0.5 s cold and under 10 ms warm, the storage map 0.9 s cold, and peak memory stays at or below 21 MB.

**Manual app checks on the Mac:**
- The 3D MacBot renders, not the fallback poster (CSP plus WebAssembly in WKWebView).
- The Permissions screen shows Full Disk Access correctly, both granted and not granted.
- HEIC photos appear in Similar photos.
- Choose… folder pickers and Reveal in Finder work.
- Scan → review → dry run → Clean up moves items to the Trash, and they can be put back.

## What Phase 15 needs
- [ ] Apple Developer ID certificate installed in the user's Keychain
- [ ] Apple-ID app-specific password set as `AC_PASSWORD` for notarytool
- [ ] Turn on `bundle.macOS.hardenedRuntime` in `tauri.conf.json` (currently `false`; notarization requires it). Re-test after: ImageIO FFI and WKWebView WebAssembly should not need extra entitlements, but confirm.
- [ ] Windows code-signing certificate (or deferred to self-signed for v1). Windows stays "coming soon" on the site until a build is ready.
- [ ] GitHub Actions secrets configured for the build.yml workflow. The workflow is still a template in `ci-templates/build.yml`: the earlier push token lacked the `workflow` scope, so it was never moved to `.github/workflows/`. It has no signing or notarization steps yet.
- [x] Bumped version to `3.0.0` in package.json, package-lock.json, Cargo.toml/Cargo.lock and tauri.conf.json; `rust-version` set to 1.77.2 (README updated to match).
- [ ] Updated README.md with the new feature set (README still describes v0.2.0)
- [ ] Draft release notes. Start from the phase list above.
- [ ] **Website when the release ships:**
  - [x] The "Coming soon… early-access v0.2.0" strip now hides itself once the site serves a 3.x DMG (`site.js`), so it needs no edit at release.
  - [x] The Dockerfile fetches `v3.0.0/MacCleanup-3.0.0-universal.dmg` and falls back to the v0.2.0 DMG until that is uploaded. `/download/mac` serves the newest `.dmg`; with none present it returns a 503 page.
  - [x] v3.0.0 DMG published by `.github/workflows/release-mac.yml` (runs on push to main and triggers the website redeploy). `scripts/release-mac.sh` is the manual alternative on a Mac.
  - The Dockerfile downloads installers without a checksum check, so pin SHA-256 hashes.
- [ ] Run everything in "Dev-Mac live-probe snapshot" above first.

## Deferred items to decide before release
- **Phase 4b (Windows app inventory)** — not built. Windows isn't shipping yet, so recommend shipping without it.
- **Phase 6b (per-cookie analysis)** — not built; it would mean opening browser databases, against the read-only promise. Recommend shipping without it.
- **Phase 12 (gamification)** — shipped and on by default. It never gates anything, can be reset in Settings, and the MacBot roaming can be turned off. Recommend shipping it on.
- **Temp files on macOS and Caches/Logs classification** — see "Known regressions / open issues".
- **Persistent duplicate-hash cache (SQLite)** — deferred. Benchmarks show repeat runs are already 2–5× faster from the OS cache; not needed for 3.0.
- **Robot skins** — deferred (not in the §6.6 brief).
- **Windows UAC elevation** — recommend dropping (see above).

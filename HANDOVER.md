# Mac Cleaner 3.0 — Handover to the next Claude session

You (the receiving Claude) are picking up a multi-phase refactor already 7 phases in. Read this document completely before writing any code. Your north-star rules, the repo conventions, the honest state of every phase, and the handback protocol are all here.

**Date of handover:** 2026-12-16
**Last commit on `main`:** `b781e9d` — Phase 6: browser data scanner
**Tests at handover:** 52/52 passing
**Repo:** https://github.com/jangirpiyush008-hash/cleanup
**Local clone:** `/Users/piyushjangir/Documents/MacCleaner-work/cleanup`

---

## 0. The user — read this first

- Name: Piyush Jangir. Dev Mac. GitHub user `jangirpiyush008-hash`.
- This is an **existing, installed, working product he uses daily**. Do NOT rebuild from scratch, do NOT rename "Mac Cleaner", do NOT change the bundle id (`dev.stackpicks.maccleanup`) unless a phase explicitly justifies it.
- He prefers direct, honest, tight communication. No fluff, no apologies, no "I understand". Lead with what you did; follow with what to do next.
- He's running into token limits across chats. Keep output dense and skip restating what's already written in `DEVELOPMENT_PROGRESS.md`.

---

## 1. Product identity (unchangeable)

| | |
|---|---|
| Name | **Mac Cleaner** (not "StackPicks Cleanup", not "MacCleanup") |
| Publisher | StackPicks |
| Stack | **Tauri 2 + Rust** backend, plain HTML/CSS/JS frontend (no React/Vue yet) |
| Platforms | macOS + Windows (both must keep building) |
| Promise | **Safe, local, read-only scan; deletion only to Trash; no network; no telemetry; no sudo** |

If you ever consider breaking any of those promises, stop and ask the user.

---

## 2. Non-negotiable rules (every phase)

1. **Safety core is immutable surface area.** Never regress `ProtectedPaths`, `DeletionEngine`, or `CommandSafetyValidator`. Extend, don't replace.
2. **Honesty over appearance.** If you can't read a path (`EACCES`), the report says *skipped_permission*, never silently "0 bytes" or "not installed". Every new scanner must distinguish these.
3. **Read-only by default.** New scanners `stat()` and classify. They never open SQLite, never parse plist contents of passwords, never touch encryption keys.
4. **Trash only.** The only deletion path is `trash::delete`. Never `rm -rf`. Never `sudo`. Never `fs::remove_*` directly.
5. **Scan-session IDs are enforced.** `cleanup()` rejects a `CleanupRequest` whose `session_id` doesn't match the current `ScanReport`.
6. **No network calls.** No `reqwest`, no `hyper`, no `ureq`. No remote fonts (Google Fonts already removed — don't re-add).
7. **Conservative classification.** Anything unknown stays Protected. We'd rather miss junk than delete a chat / password / photo.
8. **Three-tier classification everywhere** — `Protected | Review | Safe`. Per-domain enums allowed (`WhatsAppClass`, `MessagingDataClass`, `BrowserDataClass`) but semantics identical.
9. **One phase per session.** Commit at phase end. Push to `origin/main`. Update `DEVELOPMENT_PROGRESS.md`.
10. **Cross-platform compiles must stay green.** `#[cfg(target_os = "macos")]` / `#[cfg(target_os = "windows")]` guards around platform-specific code, with graceful fallback for the other.

---

## 3. Repo layout quick reference

```
cleanup/
├── DEVELOPMENT_PROGRESS.md    ← authoritative progress log — READ THIS SECOND
├── HANDOVER.md                ← this file
├── README.md                  ← user-facing docs (don't touch unless phase says)
├── src/                       Frontend (HTML/CSS/JS, pre-rewrite)
│   ├── index.html             ← Google Fonts already removed; keep local
│   ├── main.js                ← 1200+ LOC; onAction() switch is the dispatcher
│   └── styles.css
├── src-tauri/
│   ├── Cargo.toml             ← deps: tauri 2, rayon, uuid, plist, sysinfo, trash, walkdir
│   ├── tauri.conf.json        ← product name + bundle id + CSP (currently null)
│   ├── capabilities/default.json
│   ├── examples/              ← per-phase probe_*.rs utilities for live verification
│   │   ├── probe_live.rs       (FDA probe — Phase 3)
│   │   ├── probe_inventory.rs  (app inventory — Phase 4a)
│   │   ├── probe_whatsapp.rs   (WhatsApp analyzer — Phase 5a)
│   │   ├── probe_messaging.rs  (Telegram/Discord/… — Phase 5b)
│   │   └── probe_browser.rs    (browser data — Phase 6)
│   └── src/
│       ├── lib.rs             ← Tauri entry; register new commands here
│       ├── main.rs
│       ├── commands.rs        ← IPC surface — add new #[tauri::command]s here
│       ├── models.rs          ← ALL serde types; append per phase, don't restructure
│       ├── platform/
│       │   ├── mod.rs          (home(), home_volume_stats(), is_app_running())
│       │   └── permissions.rs  (Phase 3 FDA probe + Windows elevation query)
│       ├── safety/
│       │   ├── protected_paths.rs   ← two-tier SUBTREES vs FOLDERS model
│       │   ├── deletion.rs          ← Trash-only engine; re-checks at delete time
│       │   └── command_validator.rs ← shell allowlist
│       └── scanners/
│           ├── mod.rs                       ← trait + mode registry
│           ├── context.rs                   ← ScanContext (cancel + cache + progress)
│           ├── application_inventory.rs     (Phase 4a)
│           ├── whatsapp_analyzer.rs         (Phase 5a — DO NOT remove, spec rule)
│           ├── whatsapp_protected.rs        ← original Phase-1 scanner, KEEP IT
│           ├── messaging_apps.rs            (Phase 5b)
│           ├── browser_data.rs              (Phase 6)
│           └── {13 existing scanners}        (browser_cache, npm_cache, etc.)
└── SwiftReference/            ← archived SwiftUI prototype, don't touch
```

---

## 4. Commands you'll use every session

```bash
# From repo root (/Users/piyushjangir/Documents/MacCleaner-work/cleanup):
cd src-tauri && cargo build --lib          # compile check
cd src-tauri && cargo test --lib           # run all unit tests (must stay ≥52 passing)
cd src-tauri && cargo run --example probe_<name>   # live-probe your work on this Mac

# At repo root:
git status
git add -A
git -c user.email="jangir.piyush008@gmail.com" -c user.name="Piyush Jangir" commit -m "..."
git push origin main
```

**Commit author attribution** (required for every commit you make):
```
Co-Authored-By: Claude <noreply@anthropic.com>
```
(Use whatever your Claude model string is if you want to be specific — `Opus 4.7`, `Opus 4.5`, etc.)

---

## 5. Phase status at handover

Full detail per phase is in `DEVELOPMENT_PROGRESS.md`. Quick scoreboard:

| # | Phase | Status | Commit | Notes |
|---|---|---|---|---|
| 1 | Audit + baseline | ✅ | `c524dbe` | 21/21 tests at start; 10 safety issues flagged |
| 2 | Filesystem discovery (modes, cache, cancel, progress, session IDs) | ✅ | `73c7020` | Also removed Google Fonts CDN leak |
| 3 | Permission manager (macOS FDA + Windows elevation) | ✅ | `0d4b7fa` | FDA probe is the probe-and-observe pattern; never touches TCC |
| 4a | Application inventory (macOS) | ✅ | `e37d786` | 66 apps on dev Mac; Claude Desktop = 15 GB |
| 4b | Application inventory (Windows registry) | 🟡 **deferred** | | Takes `winreg` crate; small/self-contained; do alongside release prep |
| 5a | WhatsApp analyzer | ✅ | `b98aabd` | 29.4 GB iCloud backup surfaced on dev Mac |
| 5b | Messaging apps (Telegram/Discord/Slack/Teams/Zoom) | ✅ | `96c63ad` | Profile-driven; 139 MB Teams cache on dev Mac |
| 6 | Browser data scanner (7 browsers, multi-profile) | ✅ | `b781e9d` | 12 Arc profiles, 839 MB on dev Mac |
| 6b | Per-cookie expired/active analysis | 🟡 **deferred** | | Needs `rusqlite` + `.binarycookies` parser. Until then cookies stay Protected. |
| 7 | Photos + media intelligence | ✅ | Phase 7 commit | `media_report` + `probe_photos`; dev-Mac probe still to run (built in Linux cloud session) |
| 8a | Exact duplicate engine (5-stage, SHA-256, hard links) | ✅ | Phase 8a commit | `duplicate_report` + `probe_duplicates`; dev-Mac probe still to run |
| 8b | Perceptual near-duplicates (dHash) | ✅ | Phase 8b commit | `near_duplicate_report`; HEIC/WebP not decoded yet (counted unsupported); dev-Mac probe still to run |
| 8c | HEIC/HEIF/WebP/AVIF/RAW via macOS ImageIO + EXIF orientation | ✅ | Phase 8c commit | No new crates; FFI type-checked for macOS but **not yet executed** — run `cargo test --lib heic` on the Mac. Also fixed Windows build (missing `windows` features since Phase 3) |
| 9 | Storage explorer + treemap data + large files + custom roots | ✅ | Phase 9 commit | `storage_explorer`, `large_file_presets`; CustomFolder/ExternalDrive modes now actually scan; dev-Mac probe still to run |
| 10 | Deletion safety hardening | ✅ | Phase 10 commit | Backend now enforces Protected; fingerprint re-verify (mount/inode/mtime/size/hash); SHA-256 ids. **UAC prompt NOT built — conflicts with "no privilege escalation"; awaiting user decision** |
| 11 | **UI redesign + robot companion** 🔴 | ✅ | 2026-12-15 | Brand kit, 3D MacBot (Blender → GLB, 10 clips, 10 faces, companion mode), 21 app screens on real IPC, real dry run, single-page website with direct Mac download. See session 14 |
| 12 | Gamification (SQLite persistence) | ✅ | 2026-12-15 | rusqlite (bundled); XP for careful actions, never bytes; levels 1–7; 10 achievements; activity log in SQLite. See session 15 |
| 13 | Integration / end-to-end wiring | ✅ | 2026-12-15 | Every report screen stoppable (task registry + Stop/Start again); Try again fixed; custom folders for duplicates/media; Tauri-free `scan_blocking`; `tests/e2e.rs` scan → dry run → Trash in a sandboxed home. See session 16 |
| 14 | Testing, benchmarking, security review | ✅ | 2026-12-15 | 101 unit + 5 e2e green (Linux), mac/win type-check clean; security review fixes (bounded decoding, no DB opens, off-limits content, temp roots, least-privilege capabilities, hardened site server); cold/warm benchmarks via `scripts/bench.sh`. App CSP set (user-approved); hardenedRuntime left for release. See session 17 |
| 15 | **Production release** (signing, notarization, installers) | ⏳ | | **Hand back to the originating session for this** — see §10 |

---

## 6. Phase briefs (what to build when you get there)

### 6.1 Phase 7 — Photos + media intelligence

**Scope:** `src-tauri/src/scanners/photo_library.rs` and supporting models.

Discover: JPEG, PNG, HEIC, HEIF, TIFF, RAW, WebP, GIF, MP4, MOV, MKV. Walk accessible media-heavy locations: `~/Pictures`, `~/Movies`, `~/Downloads`. Skip the Photos.app library internals (`*.photoslibrary/`) — only report its total size, never traverse. Report:

- Per-type counts and totals (photos / videos / audio / docs)
- Largest videos (top 20)
- Large photos (top 20)
- "Cloud-only" HEIC placeholders (`st_blocks == 0` even when `st_size > 0`)

Classification: Media in personal folders → **Protected** (same as `LargeFilesScanner`). This module is **informational only** — user clicks through to Finder to delete.

**Non-goals:** No preview rendering, no thumbnail generation, no cloud upload. Local analysis only.

**Live probe:** `cargo run --example probe_photos`.

**Tests to add:** at least 3 — photos-library-never-traversed, totals sum, cloud-placeholder detection.

### 6.2 Phase 8 — Duplicate engine 🔴 (multi-session)

5-stage per spec:

1. Group by `(size, file_type)`.
2. Partial fingerprint (first 64 KB + last 64 KB).
3. Full streaming SHA-256 (use `sha2` crate; 64 KB buffer; never load whole file).
4. Verify byte equality (optional, after SHA match).
5. Hard-link detection via `st_ino` + `st_dev` on the same filesystem — don't double-count.

**Near-duplicate (separate, optional):** perceptual hash for images via `image` + `img_hash` crates. **Recommendation-only** — never auto-selectable.

Dedup never deletes personal files. Default decision for "which copy to keep" = user picks. If the user asks the engine to pick, pick the oldest copy in a project directory over the newest in Downloads (bias to stability, never certainty).

**Store fingerprints in SQLite** (incremental re-scan — Phase 11 brings SQLite).

Tests critical:
- Same name different content → NOT duplicates
- Different names same content → ARE duplicates
- Hard links counted once
- Near-duplicate never flagged as exact

Split into **Phase 8a** (exact duplicates + hard-link dedup) and **Phase 8b** (perceptual near-duplicate).

### 6.3 Phase 9 — Storage explorer + large files + treemap

- `src-tauri/src/scanners/storage_explorer.rs`: treemap data structure with real `st_blocks` (apparent vs allocated size).
- Large-file revamp with user-configurable thresholds (100 MB / 250 MB / 500 MB / 1 GB / 5 GB / 10 GB / custom).
- **First consumer of `ctx.custom_root`** — the `CustomFolder` and `ExternalDrive` scan modes need this scanner.

### 6.4 Phase 10 — Deletion safety hardening

- Mount-boundary check (reject deletions that cross filesystems between scan and delete).
- Content-hash check for small files (SHA-256 at scan vs re-check at delete).
- Mtime check (reject if mtime changed since scan).
- Per-operation UAC elevation prompt on Windows (deferred from Phase 3).
- Harden `ScanItem.id` → use SHA-256 of path, not FNV. Keep cross-check at cleanup time.

### 6.5 Phase 11 — Complete UI redesign 🔴 (multi-session)

**This is the biggest phase.** The current frontend is a "motherboard build" — full visual replacement needed:

- Premium dark theme (graphite / midnight blue / cyan / soft violet)
- Original robot companion with states tied to real backend events (idle, scanning, exploring, discovering, analyzing, protected, warning, cleaning, success, error)
- Bundled WOFF2 fonts (replace system fallbacks)
- New navigation: Home / Deep Scan / Full System / App Intelligence / Browser Cleaner / WhatsApp Cleaner / Messaging / Photo Cleaner / Duplicates / Large Files / Storage Explorer / Developer / Junk / Security / History / Settings
- Every screen must be functional — no placeholder pages
- Framework: **no React/Vue by default**. Keep vanilla + a lightweight component helper. Only introduce a framework if the user approves.
- Respect `prefers-reduced-motion`.

Split into **Phase 11a** (design system + home + scan + app-intelligence), **Phase 11b** (browser / whatsapp / messaging / duplicates), **Phase 11c** (storage explorer + settings + permission center + robot animation polish), possibly more.

**Replace the composite `open-permission-settings:<id>` string with structured actions** `{action, payload}` at this point.

### 6.6 Phase 12 — Gamification

SQLite-backed. Tables: `achievements`, `xp_events`, `user_level`. Spec levels 1-7. Never gate functionality. XP for "safe reviews" not "bytes deleted".

### 6.7 Phases 13-14 — Integration / testing

Wire everything together, run the full extended test matrix, benchmark on cold vs warm cache, security pass over every new scanner.

### 6.8 Phase 15 — Release

**HAND BACK TO THE ORIGINATING SESSION for this.** See §10.

---

## 7. Critical file conventions (DRY)

- **New Tauri command** → add in `commands.rs`, register in `lib.rs::invoke_handler!()`.
- **New serde type** → append to `models.rs` under a `// ─── Phase N: … ───` section marker; don't restructure existing sections.
- **New scanner** → new file in `scanners/`, add to `pub mod` list in `scanners/mod.rs`, implement `Scanner` trait (takes `&ScanContext`), register in `all_scanners()` if it should run in a standard scan.
- **Per-phase live verification** → create `src-tauri/examples/probe_<name>.rs` and run with `cargo run --example probe_<name>`. Commit the probe file.
- **Progress log** → update `DEVELOPMENT_PROGRESS.md` **at the end of every session**, in the order: new session entry → older entries unchanged.
- **Commit message format** → `Phase N[letter]: <title>` header + sections for *Shipped*, *Deferred*, *Tests*, and the Co-Authored-By trailer. Mirror existing phase commits.

---

## 8. Baseline that must never regress

```
$ cd src-tauri && cargo test --lib
...
test result: ok. 101 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out   (Phase 14, Linux; plus `cargo test --test e2e`: 5 passed)
```

If your changes drop this number, you've broken something. Fix before committing. Growing the number is expected per phase.

Key tests to keep green:
- `safety::protected_paths::*` — 12 tests, WhatsApp subtree protection is critical
- `safety::deletion::*` — 4 tests, size-mismatch + symlink-escape guards
- `safety::command_validator::*` — 4 tests
- `scanners::context::*` — 3 tests, measured_size caches / cancel propagates / coverage records
- `scanners::tests::*` — 3 tests, mode-registry membership
- `platform::permissions::tests::*` — 4 tests
- `scanners::application_inventory::tests::*` — 4 tests
- `scanners::whatsapp_analyzer::tests::*` — 4 tests
- `scanners::messaging_apps::tests::*` — 6 tests
- `scanners::browser_data::tests::*` — 7 tests

Live-probe examples (should keep working after your changes):
- `cargo run --example probe_live` — FDA state
- `cargo run --example probe_inventory` — top 20 apps
- `cargo run --example probe_whatsapp` — WhatsApp breakdown
- `cargo run --example probe_messaging` — 5 messaging apps
- `cargo run --example probe_browser` — 7 browsers, per-profile

---

## 9. Session protocol

For every session you run:

1. **Read `DEVELOPMENT_PROGRESS.md`** — the most recent session entry is your starting line.
2. **Pick ONE phase** from the roadmap (or the current phase's next sub-session). Scope it down ruthlessly — one deliverable per session.
3. **Build it.** Follow the conventions in §7.
4. **Add tests.** Every new scanner/module needs regression guards. Don't claim "done" without `cargo test` green.
5. **Live-probe on the dev Mac.** If the phase produces runtime data, write a `probe_<name>.rs` example and show the user real output.
6. **Append to `DEVELOPMENT_PROGRESS.md`** — new session entry at the top of the log, with: Shipped ✅ bullets, Deferrals 🟡, New/modified files, Test count.
7. **Commit + push.** Use the author attribution. Message mirrors existing phase commits.
8. **Summarise to the user in ≤15 lines.** Lead with headline live finding, not the implementation detail.

Hard rules:
- Don't batch two phases into one commit. Each phase gets its own commit for revert-ability.
- Don't skip the live-probe output in the summary — Piyush likes seeing what the scanner found on his real machine.
- Don't ask permission to update `DEVELOPMENT_PROGRESS.md` or push — those are expected per session.
- DO ask before: adding a new crate dep bigger than ~2 MB, changing `tauri.conf.json`, introducing a framework in the frontend, breaking cross-platform compile.

---

## 10. HANDBACK protocol — return path to deployment

**When you've finished all phases 7 through 14** (or when the user says "wrap it"):

Write a file at the repo root called **`HANDBACK.md`** and push it to `main`. Then tell the user: *"Handback written. Open your original Mac Cleaner session in Claude Code and paste the HANDBACK.md — I'll pick it up for Phase 15 (release)."*

**HANDBACK.md must contain:**

```markdown
# Mac Cleaner 3.0 — Handback for release (Phase 15)

**Date:** <YYYY-MM-DD>
**Last commit on main:** <sha> — <short message>
**Total phases shipped since handover:** <n>
**Current test count:** <N>/<N> passing

## Phases completed since handover
- Phase 7 — <one-line result>
- Phase 8a — <...>
- ...

## New scanners / modules shipped
<list of new files under src-tauri/src/>

## New Tauri commands
<list>

## Known regressions / open issues
- <any test that was removed with reason>
- <any TODO left in the code with file:line>
- <any phase intentionally skipped and why>

## Dev-Mac live-probe snapshot
<paste last successful output of each probe_*.rs example>

## What Phase 15 needs
- [ ] Apple Developer ID certificate installed in the user's Keychain
- [ ] Apple-ID app-specific password set as `AC_PASSWORD` for notarytool
- [ ] Windows code-signing certificate (or deferred to self-signed for v1)
- [ ] GitHub Actions secrets configured for the build.yml workflow
- [ ] Bumped version in package.json + Cargo.toml + tauri.conf.json + README
- [ ] Updated README.md with the new feature set
- [ ] Draft release notes

## Deferred items to decide before release
- Phase 4b (Windows app inventory) — ship without, or block release until done?
- Phase 6b (per-cookie analysis) — ship without, or block release?
- Phase 12 (gamification) — optional; ship toggled off by default?
```

The user will bring this file back to the **originating Claude Code session on his Mac** where Phase 15 (signing / notarization / release automation) happens — that session has the OS-level credentials and permission context the release needs.

---

## 11. If you get stuck

- **Can't tell what the user wants?** Default to the smaller, more conservative interpretation. Phase 11 (UI) in particular — don't guess his visual preferences; propose 2 options and ask.
- **A phase is bigger than one session?** Split it into `Na`, `Nb`, `Nc` in the progress log. Ship what you have; don't fake "done".
- **Live-probe shows no data?** Check `roots_skipped_permission` first — missing data is usually FDA, not a bug.
- **Cross-platform compile breaks?** Wrap in `#[cfg(target_os = "macos")]` / `#[cfg(target_os = "windows")]` with a graceful no-op fallback. Keep the baseline green.
- **New dep?** < 2 MB + well-maintained + MIT/Apache → add freely. Otherwise ask first.

---

## 12. Final note

The user trusts the architecture decisions already made in Phases 1-6. Don't relitigate. Don't rename types. Don't restructure `models.rs`. Append, don't rewrite.

The product's value prop is **safety first** — every classification call must err Protected. A missed junk file is acceptable. Deleting someone's WhatsApp chat or saved password is not.

Good luck. Keep it honest.

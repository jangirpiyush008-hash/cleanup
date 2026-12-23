# Mac Cleaner — Handover to the next Claude session

You (the receiving Claude) are picking up a shipped product. Read this document completely before writing any code.

**Date of this revision:** 2026-12-17
**Repo:** https://github.com/jangirpiyush008-hash/cleanup
**Local clone (on the user's Mac):** `~/Documents/MacCleaner-work/cleanup`
**Current published version:** **v3.0.2** · **v3.1.0 built on branch `claude/v3.1-universal-discovery`, not yet released** (see `IMPLEMENTATION_REPORT_V3_1.md`) (DMG live on https://cleanup-production-7d91.up.railway.app)
**Tests at this revision:** **121/121 passing on macOS** (all 22 macOS-only tests now exercised; HEIC/ImageIO FFI verified)

---

## 0. The user — read this first

- GitHub user: `jangirpiyush008-hash`. Dev Mac. Ask him for his git commit email if `git config user.email` isn't already set in his clone — this doc deliberately avoids embedding it.
- This is his **daily-used product**. Do NOT rebuild from scratch. Do NOT rename "Mac Cleaner". Bundle id is `dev.stackpicks.maccleanup` — keep it.
- He prefers direct, tight communication. Lead with the result, then what's next.
- Token-conscious — don't restate what's in `DEVELOPMENT_PROGRESS.md`, `AUDIT_V3_1.md`, or `HANDBACK.md`.

---

## 1. Product identity (unchangeable)

| | |
|---|---|
| Name | **Mac Cleaner** (not "StackPicks Cleanup", not "MacCleanup") |
| Publisher | StackPicks |
| Stack | **Tauri 2 + Rust** backend, plain HTML/CSS/JS frontend (no bundler, no React/Vue) |
| Platforms | macOS (shipping) + Windows (compiles, not shipping) |
| Promise | Safe, local, read-only scan; deletion only to Trash; no network except updater; no telemetry; no sudo |

---

## 2. Non-negotiable rules (every phase, forever)

1. **Safety core is immutable.** Never regress `ProtectedPaths`, `DeletionEngine`, `CommandSafetyValidator`, `safety/fingerprint.rs`. Extend; don't replace.
2. **Honesty over appearance.** `skipped_permission` is never silently "0 bytes" or "not installed".
3. **Read-only by default.** New scanners `stat()` and classify. Never open SQLite, never parse password files.
4. **Trash only.** Only deletion path is `trash::delete`. Never `rm`, `fs::remove_*`, `sudo`.
5. **Scan session IDs** are enforced. `cleanup()` rejects a `CleanupRequest` whose `session_id` doesn't match the current `ScanReport`.
6. **Fingerprint preflight** runs before every real deletion (`safety/fingerprint.rs` + `cleanup_preflight`). Don't skip it.
7. **No network calls** except the updater endpoint and (at build-time) the Dockerfile's curl for the DMG. No `reqwest`, no analytics.
8. **Conservative classification.** Unknown → **Review**, not SafeToClean. v3.0.1 enforced this for `~/Library/Caches/*`; keep flipping the default wherever similar logic appears.
9. **Three-tier semantics everywhere** — `Protected | Review | Safe`. Per-domain enums (`WhatsAppClass`, `MessagingDataClass`, `BrowserDataClass`) all mean the same thing.
10. **Cross-platform compile stays green.** `#[cfg(target_os = "macos")]` guards + no-op Windows fallback.

---

## 3. Phase scoreboard (current truth)

| # | Phase | Status | Commit |
|---|---|---|---|
| 1 | Repository audit + baseline (21 tests) | ✅ | `c524dbe` |
| 2 | Filesystem discovery: modes, cache, cancel, progress, session IDs | ✅ | `73c7020` |
| 3 | Permission manager (macOS FDA probe + Windows elevation) | ✅ | `0d4b7fa` |
| 4a | Application inventory (macOS) | ✅ | `e37d786` |
| 5a | WhatsApp analyzer (7 categories, 3 root probes) | ✅ | `b98aabd` |
| 5b | Messaging apps (Telegram/Discord/Slack/Teams/Zoom) | ✅ | `96c63ad` |
| 6 | Browser data scanner (7 browsers, multi-profile) | ✅ | `b781e9d` |
| 7 | Photos + media intelligence | ✅ | `f252b12` |
| 8a | Exact duplicates (5-stage SHA-256 + hard-link dedup) | ✅ | `a11b636` |
| 8b | Near-duplicates (perceptual dHash) | ✅ | `9e3a897` |
| 8c | HEIC/HEIF/WebP/AVIF/RAW via macOS ImageIO | ✅ | `f0ba988` |
| 9 | Storage explorer + treemap + large files + custom roots | ✅ | `10d4cc7` |
| 10 | Deletion safety hardening (fingerprints, preflight, SHA path_id) | ✅ | `a5ccfd3` |
| 11a+b | 3D MacBot + redesigned desktop app (21 screens, real IPC) | ✅ | `691ea87` |
| 11c | Website redesign (direct Mac download, roaming MacBot) | ✅ | `62508bc` |
| 12 | MacBot progress — SQLite XP/levels/achievements | ✅ | `7836d7f` |
| 13 | Integration: stoppable reports, custom folders, e2e tests | ✅ | `e0ed789` |
| 14 | Testing + benchmarks + security review + CSP | ✅ | `a928dc1`, `72d0e1d` |
| 15 | **Release 3.0.0** — signed release workflow, published DMG | ✅ | `a825c2c`, `5a869a5`, `46d22f4` |
| 3.0.1 | Unknown caches → Review; Claude Code bundle awareness; macOS temp allow-list | ✅ | `8b30ee9` |
| 3.0.2 | **In-app updater** via `tauri-plugin-updater` + signed `latest.json` | ✅ | `cd0b14f`, `d701c1e`, `9db7e85` |
| 4b | Windows app inventory | 🟡 **deferred** (Windows not shipping) |
| 6b | Per-cookie expired/active analysis | 🟡 **deferred** (would need SQLite open on Cookies files) |
| v4 | MacBot 4: safety engine, App Manager, Developer Center, Performance, Maintenance, Automation, Assistant, History, Search | 🟡 built; **never run on a Mac** — see `ARCHITECTURE_V4.md` |
| v3.1 | True full-system deep scan + file-level WhatsApp explorer + per-app vendor scanners (Spotify, Steam, Adobe, Claude, Office, …) + 4-bucket cleanup center + treemap UI | ⏳ **See `AUDIT_V3_1.md` for the scanner coverage matrix + prioritised backlog** |

---

## 4. Current architecture — what you're working inside

> v4: read `ARCHITECTURE_V4.md` first. The lists below describe v3.1.
> Every removal goes through `safety/authorize.rs` and `engine.rs`; new
> cleanup features add a `CandidateSet`, never another way to delete.

### Backend (Rust, Tauri 2)
```
src-tauri/src/
├── lib.rs          Tauri entry + plugin wiring (opener, dialog, updater, process)
├── main.rs         thin wrapper
├── commands.rs     25 #[tauri::command] IPC handlers
├── models.rs       all serde types; append-only
├── progress.rs     SQLite XP / levels / activity log (Phase 12)
├── platform/
│   ├── mod.rs      home(), volume stats, is_app_running()
│   ├── permissions.rs    FDA probe + Windows elevation
│   └── imageio.rs  macOS ImageIO FFI for HEIC/RAW decoding
├── safety/
│   ├── protected_paths.rs    two-tier deny-list + /var/folders allowed (v3.0.1)
│   ├── deletion.rs           Trash-only engine with symlink + size checks
│   ├── command_validator.rs  shell allow-list
│   └── fingerprint.rs        scan-time fingerprints + delete-time verify (Phase 10)
└── scanners/
    ├── mod.rs                Scanner trait + mode-aware registry
    ├── context.rs            ScanContext (cancel + cache + progress + coverage)
    ├── application_inventory.rs  (Phase 4a)
    ├── whatsapp_analyzer.rs      (Phase 5a — deep)
    ├── whatsapp_protected.rs     (Phase 1 — simple; kept per spec)
    ├── messaging_apps.rs         (Phase 5b)
    ├── browser_data.rs           (Phase 6)
    ├── photo_library.rs          (Phase 7)
    ├── duplicates.rs             (Phase 8a)
    ├── near_duplicates.rs        (Phase 8b)
    ├── storage_explorer.rs       (Phase 9)
    ├── large_files.rs            (Phase 9 rewrite — user-configurable threshold)
    └── {dev/editor/homebrew/xcode-sims/docker/npm/uv/temp/logs/ios-backups/app-cache/browser-cache}
```

### Frontend (plain HTML/CSS/JS)
```
src/
├── index.html      bundled fonts, bundled Three.js, strict CSP
├── main.js         state object + ACTIONS dispatcher
├── app.css
├── brand/          synced to landing/brand by `npm run brand:sync`
├── lib/            ipc.js, fmt.js, html.js, robot-host.js, sfx.js, activity.js
└── views/
    ├── shell.js    nav + routes
    ├── home.js     dashboard
    ├── scan.js     scan + results + preflight + cleanup flow
    ├── data.js     per-topic reports (apps/whatsapp/browsers/messaging/media/duplicates/storage)
    └── system.js   permissions + settings + robot profile + About
```

### Website
```
landing/           served by Node from a Docker container on Railway
Dockerfile         fetches the latest DMG from GitHub Releases at build time
```

### Release pipeline
```
.github/workflows/release-mac.yml
├── check          detects whether v$VERSION DMG is on the release yet
├── dmg            macos-15, universal build, signed with ed25519 updater key, uploads DMG + sha256 + sig + latest.json
└── redeploy       pushes empty commit so Railway rebuilds the website
```

---

## 5. Commands you'll use every session

```bash
# From repo root:
cd src-tauri && cargo build --lib
cd src-tauri && cargo test --lib        # must stay ≥121 on macOS (≥156 from v3.1)
cd src-tauri && cargo run --example probe_<name>   # live probes per phase
cd src-tauri && cargo test --release    # full matrix including e2e

# Git — ask the user for his commit email if not already set in config:
git add -A
git commit -m "..."                     # respects local user.email / user.name
git push origin main                    # triggers release-mac.yml if version bumped
```

**Every commit** ends with:
```
Co-Authored-By: Claude <noreply@anthropic.com>
```
(Use the specific model string if you want — `Opus 4.7`, etc.)

---

## 6. The release pipeline (how the user actually gets your work)

**Version bump → push → ~15 min → user has it.** Here's the chain:

1. You edit a file. Bump version in `src-tauri/Cargo.toml`, `src-tauri/tauri.conf.json`, `package.json`, and in `Dockerfile` (MAC_URL + RELEASE_TAG + inline cache-bust key — all three must change).
2. `cargo update -p maccleanup` to refresh Cargo.lock.
3. Commit + push to `main`.
4. GitHub Actions `release-mac.yml` fires:
   - `check` — sees DMG for new version missing → `need=true`
   - `dmg` — macos-15 runner, universal build (~10 min), signs with ed25519 (requires `TAURI_SIGNING_PRIVATE_KEY` + `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` secrets — set), produces `MacCleanup-X.Y.Z-universal.dmg` + `.sha256` + `.sig` + `latest.json`, uploads to GH release
   - `redeploy` — pushes empty commit to main so Railway rebuilds the Docker image with the new DMG
5. Railway rebuilds. **Important:** the inline `RUN echo "release-tag-key: vX.Y.Z"` in `Dockerfile` must change per version or Railway reuses the stale `curl` layer. Bumping that string is part of every release.
6. Website serves the new DMG; `latest.json` is live at `.../releases/latest/download/latest.json`.
7. Users with v3.0.2+ installed see the update in Settings → About on next launch (or when they click Check now).

### Gotchas I burned time on (don't repeat)
- **macos-14 runner retired.** Workflow pins `macos-15`.
- **Step-level `env:` isn't ready at step-level `if:` time.** The signing step's `if: env.TAURI_SIGNING_PRIVATE_KEY != ''` evaluates before the env is populated → step skipped. Move the env to the **job level**. Done in `9db7e85`.
- **Railway's Docker cache doesn't invalidate on ARG changes alone** — BuildKit hashes raw RUN command text. The `echo "release-tag-key: v..."` inside the RUN command text is the only reliable cache-bust. Change it every release.
- **The automated "redeploy" commit is empty.** It triggers Railway to try to deploy but does NOT change the Dockerfile. Without the inline cache-bust key, Railway rebuilds with cached layers → serves stale DMG.

---

## 7. What's live right now (v3.0.2, verified 2026-12-17)

### Current published artefacts

| | |
|---|---|
| Latest DMG | https://github.com/jangirpiyush008-hash/cleanup/releases/download/v3.0.2/MacCleanup-3.0.2-universal.dmg |
| Size | 11,739,319 bytes (~11.2 MB) |
| SHA-256 | published as `.sha256` next to the DMG |
| Updater signature | `MacCleanup-3.0.2-universal.dmg.sig` (ed25519, 420 B) |
| Updater manifest | https://github.com/jangirpiyush008-hash/cleanup/releases/latest/download/latest.json |
| Website download | https://cleanup-production-7d91.up.railway.app/download/mac |
| GitHub release page | https://github.com/jangirpiyush008-hash/cleanup/releases/tag/v3.0.2 |

### Release pipeline state

| | |
|---|---|
| `TAURI_SIGNING_PRIVATE_KEY` GH secret | ✅ set |
| `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` GH secret | ✅ set (empty — key has no password) |
| `release-mac.yml` workflow | ✅ working end-to-end: check → dmg (sign + latest.json) → redeploy |
| Last successful run | `49796609859` (signing step **success**, not skipped) |
| Railway Docker cache | ✅ bust working (via inline `release-tag-key` in RUN) |
| Website serves 3.0.2 | ✅ confirmed via `/api/downloads` |

### Verified behaviours (as of this handover)

- **In-app updater** fully wired. User clicks Settings → About → "Check now" → updater polls `latest.json` → signature verified against embedded public key → downloads new DMG → relaunches on new version. Pipeline is ready for v3.0.3+ users to auto-install.
- **121/121 tests passing on macOS** (`cargo test --lib`). The 22 macOS-only tests that the other Claude never ran (ImageIO FFI, FDA probe, macOS registries in browser/messaging/app-inventory scanners) are now verified on real hardware.
- **5/5 end-to-end tests passing** (`cargo test --release --test e2e`).
- **macOS temp allow-list fixed** — `/var/folders` + `/private/var/folders` added to `is_within_any_temp` in `safety/protected_paths.rs`. Previously broke 5 tests on real Macs.
- **Unknown Caches default to Review** (was SafeToClean). Fix in `scanners/app_cache.rs`. "Select Safe items" no longer auto-ticks unattributed ≥50 MB folders under `~/Library/Caches`.
- **Claude Code vm_bundles awareness** — `scanners/dev_cache.rs` now includes `~/Library/Application Support/Claude/vm_bundles` + `Cache` + `Cache.noindex`. Surfaces 11+ GB of sandbox snapshots on heavy users (confirmed on dev Mac).

### Known gaps (nothing broken, just not done)

- **App is unsigned (ad-hoc signature only)** — first-launch Gatekeeper prompt ("right-click → Open") persists until Apple Developer ID cert ($99/year) is wired in. User-only step; not blocking anything the updater does.
- **Website Dockerfile still uses `MAC_FALLBACK_URL=...v0.2.0...`** — safe (fallback never triggers when the current DMG is up), but worth bumping to v3.0.2 at some point so a true outage fails less embarrassingly.
- **22 macOS-specific tests have now run, but only on one Mac.** CI still runs them only when triggered on a macos-15 runner by the release workflow.

---

## 8. If the user asks for v3.1

> **Update (Session 18):** v3.1.0 is implemented on branch `claude/v3.1-universal-discovery`: discovery engine, storage intelligence screens, 4-bucket Cleanup Center, desktop MacBot, and an updater fix (releases now ship the `.app.tar.gz` the updater can install). Linux: 136 lib + 5 e2e. **Before merging:** run the real-Mac checklist in `IMPLEMENTATION_REPORT_V3_1.md` §4. Merging to `main` publishes 3.1.0 to every user. The text below is the original plan, kept for history.

**Read `AUDIT_V3_1.md` first.** It has the scanner coverage matrix and a prioritised backlog. Headline: v3.0 is a classification engine; v3.1 wants a *discovery* engine (unknown apps, unattributed data bucket, true FullSystem mode different from Deep, file-level WhatsApp explorer, treemap, 4-bucket cleanup center, per-app vendor scanners for Spotify/Steam/Adobe/Claude Desktop/Office).

**v3.1 is multi-session work (4-6 weeks estimated).** Do NOT promise to ship all of it in one session. Pick a tier from the audit backlog:
- **Tier 0** — smoke-test v3.x on the Mac first; this blocks everything else
- **Tier 1** — small, high-impact fixes (FullSystem ≠ Deep, custom_root to every scanner, `st_blocks` everywhere)
- **Tier 2** — WhatsApp file-level explorer
- **Tier 3** — Unattributed data bucket
- **Tier 4** — new app profiles

One phase per session. Commit, push, update `DEVELOPMENT_PROGRESS.md` at the end of each.

---

## 9. Baseline that must never regress

- `cargo test --lib` on macOS: **121 passed, 0 failed, 0 ignored**
- `cargo test --release --test e2e`: 5/5 passing
- Compile on `aarch64-apple-darwin`, `x86_64-apple-darwin`, and (for parity) `x86_64-unknown-linux-gnu`

Growing the test count is expected per phase. Shrinking it or disabling tests is not.

---

## 10. If a build breaks

- **Compile failure** — `cargo check` locally, fix.
- **Test failure** — `cargo test --lib 2>&1 | grep FAILED` to find the test, open the file, read the assertion, fix the code OR fix the test if the assertion was wrong (and say so in the commit message).
- **GitHub Actions failure** — `gh run view <id> --repo jangirpiyush008-hash/cleanup --log-failed | tail -40`.
- **Railway stuck on old DMG** — bump the inline `release-tag-key` in Dockerfile, push.

---

## 11. Handback protocol (when you're done with a phase)

Write a short summary to `DEVELOPMENT_PROGRESS.md` (append-only, newest at top):
- What shipped ✅
- What deferred 🟡
- Files changed
- Test count delta
- A live-probe excerpt if the phase produced runtime behaviour

Then commit + push. Don't wait for approval unless you touched a non-negotiable (safety core, updater key, bundle id, product name).

---

## 12. Updater signing key (important)

The in-app updater signs releases with an ed25519 key. The **public key is committed** in `src-tauri/tauri.conf.json` under `plugins.updater.pubkey`. The **private key lives in GitHub Secrets** as `TAURI_SIGNING_PRIVATE_KEY` (password: empty, stored as `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`). Don't rotate either without a plan — rotating the public key means every installed user has to manually download the next DMG once; the updater will stop verifying signed updates from the old key.

The private key also exists in Piyush's password manager. If you need it for a one-off local signing test, ask him.

---

## 13. Final note

The architecture decisions in Phases 1-14 + the 3.0.1/3.0.2 patches are load-bearing. Don't relitigate. Append, don't rewrite.

The user's trust is in the safety guarantees and the honesty of the reports. A missed junk file is acceptable. Deleting a password, chat database, saved photo, or personal document is not.

Good luck. Keep it honest.

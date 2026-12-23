# Mac Cleaner — compatibility matrix (v4.1.0)

What "supported" means here: the build targets it, and the code paths for it
exist. The **Verified** column says how far each claim has actually been
checked. Nothing in this table is marked verified on hardware that was not
used.

Legend — **Hardware**: ran on that real Mac. **Built**: compiled and
type-checked for that target, not run. **Pending**: needs a real Mac test.

**No one has confirmed 4.x on a Mac yet.** Its macOS code is type-checked from
Linux only. The first push of this branch starts the tests in
`.github/workflows/ci.yml` on Apple silicon and Intel runners.

## Operating system

| macOS | Supported | Notes | Verified |
|---|---|---|---|
| 26 (Tahoe) | ✅ | Same APIs as 15. | Pending |
| 15 Sequoia | ✅ | CI builds on a `macos-15` runner. | Built (CI) · 3.0.2 ran on hardware |
| 14 Sonoma | ✅ | | Pending |
| 13 Ventura | ✅ | | Pending |
| 12 Monterey | ✅ minimum | `LSMinimumSystemVersion` 12.0; the release workflow refuses to publish otherwise. The updater refuses to offer a release whose `minimum_macos` is newer than the running macOS. | Pending |
| 11 and older | ❌ | WebKit in macOS 11 lacks CSS features the UI uses (`color-mix`, `:has`). | — |

## CPU architecture

One **universal** binary (arm64 + x86_64). The release workflow checks both
slices with `lipo -archs` before publishing.

| Hardware family | Arch | Supported | Verified |
|---|---|---|---|
| Apple silicon: M1, M1 Pro/Max/Ultra | arm64 | ✅ | 3.0.2: Hardware · 3.1: Built |
| Apple silicon: M2 family | arm64 | ✅ | Built |
| Apple silicon: M3 family | arm64 | ✅ | Built |
| Apple silicon: M4 family and later | arm64 | ✅ | Built |
| Intel Macs (2017+, with macOS 12+) | x86_64 | ✅ | Built (`x86_64-apple-darwin` type-check) |
| Intel under Rosetta | — | Not needed: the binary is universal. | — |

## Models

MacBook Air, MacBook Pro, iMac, Mac mini, Mac Studio, Mac Pro: no
model-specific code. Model differences that matter are handled at run time:

| Difference | Handling |
|---|---|
| Battery vs desktop | IOKit power-source check. On battery, Balanced uses at most 2 walker threads. Desktops report "no battery" and are never throttled. |
| CPU cores (4 to 24+) | Walker threads: Low resource 1, Balanced 2–4, Thorough up to 16, never more than the CPU count. |
| Disk size and layout | Capacity/used/available come from the volume (`statvfs`/`getmntinfo`), never assumed. |
| Older/slower disks | Low resource adds a 2 ms pause per folder. |

## File systems and volumes

| Volume | Walked | Notes |
|---|---|---|
| APFS startup (sealed system volume) | No | Read-only and sealed. Its size is reported as a volume statistic ("macOS (sealed system)"), not walked. |
| APFS Data volume (`/System/Volumes/Data`) | Yes (Full) | Firmlinked paths shown under their usual names (`/Users`, `/Applications`, …). |
| Preboot / VM / Recovery / Update | No | Hidden by macOS (`MNT_DONTBROWSE`). |
| External APFS / HFS+ / exFAT / FAT32 | Opt-in | "Include other volumes" in Full scope, or map one drive from Drives. |
| Disk images (mounted DMGs) | Opt-in | Same as external. |
| Network shares (SMB/AFP/NFS) | No | Listed in Drives, never walked. |
| Time Machine local snapshots | No | Not measurable without privileges: reported as *Not measurable*, never as zero. |
| Purgeable space | No | Same. Finder's numbers include it, so they won't match exactly; the app says so. |
| iCloud Drive / File Provider "cloud-only" files | Yes | Counted by allocated bytes (≈0 on disk); `SF_DATALESS` files are marked "cloud only" and never downloaded. |

## Permissions

| Permission | Required | Effect without it |
|---|---|---|
| None (default) | — | Everything readable by the user is mapped; protected folders are listed as *No permission* with the reason. |
| Full Disk Access (optional) | No | TCC-protected folders (Mail, Messages, Safari, some containers) become measurable. The app never works around TCC, SIP or file permissions, and never asks for an administrator password. |
| Screen recording / Accessibility | Never | The desktop MacBot is an ordinary transparent window. |

## Languages

UI is English only. File names in any script are handled as UTF-8 (lossy for
invalid byte sequences).

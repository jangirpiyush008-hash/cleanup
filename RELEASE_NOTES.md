# Mac Cleaner release notes

Newest first. The section for a version becomes its GitHub release body
and the "What's new" text in the in-app updater (scripts/release-notes.mjs).

## 4.1.0

- Privacy & Security: shows whether disk encryption, the firewall and other macOS protections are on, and which programs start by themselves. It only reads.
- Similar photos can be cleaned too. Nothing is preselected, and a photo that looks alike always stays.
- Drive health, as the startup drive reports it.
- Automation can also check while MacBot is closed. Off until you switch it on.
- Search has a file type filter.
- Items on a read-only disk now say so.

## 4.0.0

**New**
- App Manager: every app with the data it keeps, and an uninstall that lists each file for you to pick.
- Duplicate Finder can now move extra copies to the Trash. One copy always stays.
- Developer Center: storage by tool, build output in your projects, Docker and simulators.
- Performance: processor, memory, disk, network, battery and heat, live.
- System Maintenance: ten separate tasks, each with its own confirmation.
- History lists every item and can put it back from the Trash.
- Automation: optional reminders and reviews. They only report; nothing is cleaned on a schedule.
- Assistant: ask about your storage in plain words. Runs on your Mac.
- Search across everything MacBot has measured (⌘K).
- Protection rules: choose folders and apps MacBot must never touch.

**Better**
- The same file found by two scanners is counted once.
- Sizes are the space files really use on disk.
- Items that can't be cleaned say why.
- The storage map shows folders inside folders, file types, and what has grown.

## 3.1.1

- In-app updates now work when Mac Cleaner was opened straight from a download or the disk image. macOS runs such apps from a temporary read-only copy, so the update couldn't be installed ("Read-only file system"). Mac Cleaner now spots this and offers **Move to Applications and reopen** in Settings → Updates.
- The website's download button now switches to a new version as soon as its release is published.

## 3.1.0

**Storage intelligence**
- New universal discovery engine: walks every folder macOS allows (hidden ones included), counts allocated bytes, collapses hard links, never follows symbolic links or crosses into other volumes.
- Storage overview with capacity, used, available, measured and *not measured* space, a category treemap, and drill-down into any folder.
- System Data explorer: caches, logs, app data, containers, iOS backups, simulators, Mail, Messages, iCloud and more, each measured or clearly marked as not measurable (snapshots, purgeable space).
- Hidden files explorer, drives and volumes, and app storage with confidence-rated attribution of data folders to apps, shared vendor data and leftovers.
- Coverage report per location (fully read, partly read, no permission, not present…) with Full Disk Access hints and a targeted re-check. Places that weren't read are never shown as empty.

**Cleaning**
- Cleanup Center with four buckets: Safe, Review, Protected, Unclassified. "Select all Safe" only selects Safe items; Unclassified is never selectable. Same dry run, confirmation and Trash-only cleanup as before.
- Full system Smart Scan now does more than Deep: it adds a full storage map and offers old leftovers from uninstalled apps for review.
- Cleanup progress per item, shown only as the Trash confirms each move.

**Scanning**
- Speed modes: Low resource, Balanced (fewer threads on battery) and Thorough. Pause and resume. Remaining-time estimate for full scans.

**MacBot**
- Optional MacBot on the desktop: a small transparent window that reacts to real scan and cleanup events. No screen recording, no extra permissions; its lasers are only an animation.

**Updates**
- Fixed in-app updates: releases now ship the signed app archive the updater can install (3.0.2 pointed it at the DMG). Update center shows the latest version, release notes, download size, minimum macOS, progress, signature verification and "Restart to complete", and checks that the new version is running after restart.

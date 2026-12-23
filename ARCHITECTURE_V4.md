# MacBot 4 — architecture, comparison with Mole, and plan

MacBot is the name in the app. The bundle name (`Mac Cleaner`), bundle id and
updater key are unchanged, because changing them would break in-app updates
for people who already have the app.

## 1. How the app is put together

```
UI (src/, plain ES modules)        shows ids and numbers, never sends paths to clean
   │ Tauri IPC
commands.rs, commands_v4.rs        thin; checks the caller, loads the rules
   │
   ├─ discovery/                   one read-only walker: sizes, categories, coverage
   ├─ scanners/                    find candidates; merge.rs removes overlap
   ├─ app_manager.rs               apps, their data, uninstall plans
   ├─ developer.rs                 tools, build output, Docker, simulators
   ├─ performance.rs, platform/    live readings from native interfaces
   ├─ maintenance.rs               fixed list of single tasks
   ├─ automation.rs                scheduled checks, read-only
   └─ assistant.rs                 fixed questions answered from existing results
   │
safety/authorize.rs                every refusal reason lives here
engine.rs                          the only path to the Trash
history.rs                         SQLite record, restore, settings, measurements
```

### The only way a file can move

1. The backend builds a **candidate set** (scan, uninstall, build output or
   duplicates) and keeps it. The page gets ids.
2. The page sends back a session id and the ticked ids. Unknown ids are refused.
3. Each item is checked again: location, your protection rules, owner app
   closed, unchanged since the scan, no links or other disks. Duplicates are
   also compared byte for byte with a copy that stays.
4. The intended move is written to history, then the item goes to the Trash.
5. History records where it went. It says "put back" only after finding that
   exact file in the Trash with its original place free.

If any check can't be answered, the file stays where it is.

Four maintenance tasks don't use the Trash, because the data belongs to
another tool that removes it itself: Homebrew cleanup, Docker build cache,
Docker untagged images, and simulators whose system is gone. Each says
"Can't be undone" and has its own confirmation.

## 2. Compared with Mole

Mole (github.com/tw93/Mole, commit `e1180cc`) was read as a list of features.
It is GPL-3.0; no code, path tables or text were copied.

| Area | Mole | MacBot 3.1 | MacBot 4 |
|---|---|---|---|
| Cache, log and temp cleanup | Yes | Yes | More tools, overlap removed, a reason for every refusal |
| Preview | `--dry-run` | Dry run | Dry run for every kind of cleanup |
| Protected list | Whitelists | Built in only | Built in, plus your folders and apps |
| Uninstall with leftovers | Yes | No | Yes, each file listed and picked by you |
| Project build output | `purge` | No | Yes, skips anything Git tracks |
| Installer files | `installer` | No | Yes, as part of the scan |
| Disk explorer | `analyze` | Map | Nested map, file types, growth over time |
| Live system view | `status` | No | Yes |
| Maintenance | `optimize` | No | Ten single tasks |
| History | Log | Counts only | Per item, with restore |
| Duplicates and similar photos | No | Report only | Duplicates can be cleaned; photos stay a report |
| Scheduled checks, assistant | No | No | Yes, read-only |
| Slimming universal apps | `slim` | No | **Left out**: it edits signed apps |
| Tasks needing `sudo`, Touch ID for `sudo` | Yes | No | **Left out**: MacBot never asks for administrator rights |
| Local snapshots | Yes | Shown | Shown, not deleted |

## 3. Phases

| Phase | Work | State |
|---|---|---|
| 0 | This document | Done |
| 1 | Authorizer, engine, history, rules | Done |
| 2 | Wider scan, classification, scanner report | Done |
| 3 | File types, growth, nested map, search | Done |
| 4 | App Manager and uninstall | Done, needs a Mac run |
| 5 | Developer Center | Done, needs a Mac run |
| 6 | Performance | Done, needs a Mac run |
| 7 | Maintenance and automation | Done, needs a Mac run |
| 8 | Assistant | Done |
| 9 | Screens | Done; checked with sample data in Chromium and against the real engine in the Linux build |
| 10 | Real-Mac verification and release | **Open** |

"Needs a Mac run" means it was type-checked for macOS and its logic tested on
Linux, but the macOS-only parts have never run on a Mac.

## 4. Known limits

- Reports from scheduled checks appear inside the app only, and checks run
  only while it is open.
- "Last opened" comes from macOS and is missing for some apps. A missing date
  is shown as such, never as "unused".
- App Store and ordinary apps are not checked for newer versions; only
  Homebrew is asked, when you press the button.
- Similar photos can be compared and shown in Finder, not cleaned.
- Growth needs two complete maps of the same kind.
- Windows type-checks from the same code, but most v4 screens are for macOS.

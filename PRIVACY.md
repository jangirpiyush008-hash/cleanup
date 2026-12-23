# Mac Cleaner — privacy (v4.1.0)

Short version: Mac Cleaner runs entirely on your Mac. It reads file *sizes and
dates*, not file *contents*, except where listed below. It sends nothing
about you or your files anywhere.

## What it reads

| What | How | Why |
|---|---|---|
| Folder and file metadata | `lstat`: size, allocated blocks, dates, flags, inode | Measuring storage |
| Folder names | Directory listing | Classifying folders (e.g. `Caches`, `DerivedData`) |
| App bundles' `Info.plist` | Parsed for bundle id, name, version | Linking data folders to apps |
| Small cleanup candidates | SHA-256 of Smart Scan items up to 1 MiB, computed during the scan and kept in memory | Cleanup re-checks it, so nothing that changed since the scan is moved |
| Files of equal size in folders you check for duplicates | Content is hashed and compared, never kept | Finding identical files |
| macOS protection status and start-up program files | macOS's own status tools; the program's name only, never its arguments | Privacy & Security screen |
| Images (Duplicates / Similar photos) | Pixel data, only in folders you scan for duplicates | Finding duplicates |

## What it never reads

- Message, chat or mail contents (WhatsApp, Messages, Mail, Telegram, Slack, …). These folders are **measured but never listed** in the folder browser.
- Passwords, keychains, cookies, browser history, or any other app's databases.
- Documents' contents, except to compare possible duplicates in folders you choose to check.
- The screen or other apps' windows. The desktop MacBot does not record the screen and needs no Screen Recording or Accessibility permission.

## Network

The only network request is the **update check**: the app downloads
`latest.json` from the project's GitHub releases (at most once a day when
"Check automatically" is on, or when you click *Check now*), and the update
archive if you choose to install it. No identifiers, file information or
statistics are sent. You can turn automatic checks off in Settings → Updates.

## What it stores

| Data | Where | Contents |
|---|---|---|
| Activity log and MacBot progress | SQLite file in the app's data folder | Scan/cleanup counts, sizes per category, dates. No file names or paths. |
| Cleanup history | `operations.sqlite` in the app's data folder | **Names and full paths** of items you moved or tried to move, so they can be put back. Clear it in History. |
| Storage measurements | Same file | Paths and sizes of large folders, to show growth. Clear it in Growth. |
| Protection rules, folders and schedule | Same file | What you set |
| Preferences | WebView local storage | Theme, sound, motion, companion, update settings |
| Scan results | Memory only | Discarded when the app quits |

## What it changes

Only what you confirm in a cleanup, and only by **moving items to the
Trash** (restorable from History or Finder). Protected items can't be selected. No
administrator password is ever requested.

If you switch on "Also check while MacBot is closed", MacBot adds one schedule
file, `~/Library/LaunchAgents/dev.stackpicks.maccleanup.checks.plist`.
Switching it off removes that file.

System Maintenance has four tasks that remove data permanently, because it
belongs to Homebrew, Docker or Xcode and can't go through the Trash. They are
marked "Can't be undone" and each needs its own confirmation.

"Check Homebrew updates" and Homebrew's own cleanup run Homebrew, which may
use the network under its own settings.

## Permissions

Full Disk Access is optional and only makes more folders measurable. Without
it, protected folders are shown as *No permission* — never as empty.

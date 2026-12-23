#!/bin/bash
# Checks a built .app and opens it: both processor types, a valid (ad-hoc)
# signature, still running after 20 seconds, its databases created, and no
# crash report. Leaves screenshots in ./smoke.
set -euo pipefail
APP=$(ls -d "$1"/*.app | head -1)
PL="$APP/Contents/Info.plist"
BIN=$(/usr/libexec/PlistBuddy -c 'Print :CFBundleExecutable' "$PL")
ID=$(/usr/libexec/PlistBuddy -c 'Print :CFBundleIdentifier' "$PL")
ARCHS=$(lipo -archs "$APP/Contents/MacOS/$BIN")
echo "$APP  $ID  [$ARCHS]"
[[ " $ARCHS " == *" arm64 "* && " $ARCHS " == *" x86_64 "* ]]
codesign --verify --deep --strict "$APP"
mkdir -p smoke
open "$APP"
sleep 20
PID=$(pgrep -x "$BIN")
echo "running as $PID"
ps -o pid,rss,etime,command -p "$PID"
screencapture -x smoke/launch.png || echo "no screenshot on this machine"
DATA="$HOME/Library/Application Support/$ID"
ls -la "$DATA"
sqlite3 "$DATA/operations.sqlite" .tables
if ls "$HOME/Library/Logs/DiagnosticReports" 2>/dev/null | grep -i "^$BIN"; then echo "crash report found"; exit 1; fi
kill "$PID"
sleep 2
# The scheduled checks run without a window and must end by themselves.
"$APP/Contents/MacOS/$BIN" --background-checks & CHECK=$!
for _ in $(seq 20); do kill -0 "$CHECK" 2>/dev/null || break; sleep 1; done
if kill -0 "$CHECK" 2>/dev/null; then kill "$CHECK"; echo "background check did not end"; exit 1; fi
wait "$CHECK"
echo "background check ended"

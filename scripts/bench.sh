#!/usr/bin/env bash
# Phase 14 benchmark driver: cold vs warm runs of every scan and report.
#
#   scripts/bench.sh [home-dir] [ops...]
#
# home-dir  folder used as $HOME and as the root for folder-based ops.
#           Build a synthetic one with:
#             src-tauri/target/release/examples/bench fixture /tmp/mc-bench-home
#           Default: your real home (read-only, nothing is changed).
# ops       default: all of them.
#
# Cold = the OS file cache is dropped first. Linux: needs root
# (/proc/sys/vm/drop_caches). macOS: needs `sudo purge` — run the script
# with sudo, or cold runs are reported as "n/a" and only warm runs happen.
# Warm = median of 3 runs straight after.
#
# Prints a Markdown table. The benchmark binary is read-only.

set -euo pipefail
cd "$(dirname "$0")/../src-tauri"
BIN=target/release/examples/bench
[ -x "$BIN" ] || cargo build --release --example bench >&2

HOME_DIR="${1:-$HOME}"
shift || true
OPS=("$@")
[ ${#OPS[@]} -gt 0 ] || OPS=(scan-quick scan-deep scan-folder storage duplicates near media apps browsers messaging whatsapp)

drop_cache() {
  sync
  if [ -w /proc/sys/vm/drop_caches ]; then echo 3 > /proc/sys/vm/drop_caches; return 0; fi
  if command -v purge >/dev/null && [ "$(id -u)" = 0 ]; then purge; return 0; fi
  return 1
}

run() { HOME="$HOME_DIR" "$BIN" "$1" "$HOME_DIR"; }
field() { sed -E "s/.*\"$1\":([0-9.]+).*/\1/"; }

echo "| Operation | Cold (ms) | Warm median (ms) | Peak RSS (MB) | Found | Files | Bytes |"
echo "|---|---:|---:|---:|---:|---:|---:|"
for op in "${OPS[@]}"; do
  cold="n/a"
  if drop_cache; then cold=$(run "$op" | field ms); fi
  w=()
  last=""
  for _ in 1 2 3; do last=$(run "$op"); w+=("$(echo "$last" | field ms)"); done
  med=$(printf '%s\n' "${w[@]}" | sort -n | sed -n 2p)
  echo "| $op | $cold | $med | $(echo "$last" | field peak_rss_mb) | $(echo "$last" | field items) | $(echo "$last" | field files) | $(echo "$last" | field bytes) |"
done

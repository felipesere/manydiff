#!/usr/bin/env bash
# Render the demo off-screen to a PNG (no window, no screen-recording permission).
#
#   scripts/shot.sh out.png                      # initial state
#   scripts/shot.sh out.png "1 j" "2" "cmd-e"    # replay keystrokes first
#   SIZE=1100x700 scripts/shot.sh narrow.png     # different window size
set -euo pipefail
out="$1"; shift
args=()
for k in "$@"; do args+=(--keys "$k"); done
cd "$(dirname "$0")/.."
cargo run -q --features shots -- --demo --size "${SIZE:-1500x950}" \
  --screenshot "$(cd "$(dirname "$out")" && pwd)/$(basename "$out")" ${args[@]+"${args[@]}"}

#!/usr/bin/env bash
# Rebuild and relaunch manydiff on a fresh demo repo whenever the source changes.
# Close the window or save a file and it restarts on the next edit.
set -euo pipefail
cd "$(dirname "$0")/.."
exec watchexec --restart --clear --watch src --watch Cargo.toml --exts rs,toml \
  -- cargo run -q -- --demo "$@"

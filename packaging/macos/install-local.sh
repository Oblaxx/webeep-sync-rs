#!/usr/bin/env bash
# Rebuilds the app from the local sources, replaces the copy in /Applications and opens it.
# Touches nothing on GitHub.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
[[ -f "$HOME/.cargo/env" ]] && . "$HOME/.cargo/env"

"$ROOT/packaging/macos/build-app.sh" --no-dmg

# quit the running copy, if any, so the new one can start
pkill -x webeep-sync || true
sleep 1
rm -rf "/Applications/WeBeep Sync.app"
ditto "$ROOT/target/macos/WeBeep Sync.app" "/Applications/WeBeep Sync.app"
open "/Applications/WeBeep Sync.app"
echo "installed and opened"

#!/usr/bin/env bash
set -euo pipefail

directory=${1:?verified comparison directory required}
# AppKit uses the desktop appearance for the unmodified Dark bundles.
# The Light bundles have an explicit per-bundle Aqua preference.
appearance='tell application "System Events" to tell appearance preferences'
dark_mode() { osascript -e "$appearance to get dark mode"; }
restore_appearance() {
  local status=$?
  if ! osascript -e "$appearance to set dark mode to false" || [[ "$(dark_mode)" != false ]]; then
    echo "Failed to restore the runner desktop appearance" >&2
    if (( status == 0 )); then status=1; fi
  fi
  exit "$status"
}
original_dark=$(dark_mode)
case "$original_dark" in
  false)
    trap restore_appearance EXIT
    osascript -e "$appearance to set dark mode to true"
    ;;
  true) ;;
  *) echo "Unable to determine the runner desktop appearance" >&2; exit 1 ;;
esac
test "$(dark_mode)" = true
python3 Scripts/rust_migration/settings-window/check.py "$directory/reference/CodeRim.app" "$directory/candidate/CodeRim.app" "$directory/captures"
python3 Scripts/rust_migration/settings-window/compare.py "$directory/captures"

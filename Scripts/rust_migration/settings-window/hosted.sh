#!/usr/bin/env bash
set -euo pipefail

directory=${1:?verified comparison directory required}
if [[ -e "$directory/captures" || -L "$directory/captures" ]]; then
  echo "Settings capture output already exists: $directory/captures" >&2
  exit 1
fi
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
capture_status=0
python3 Scripts/rust_migration/settings-window/check.py "$directory/reference/CodeRim.app" "$directory/candidate/CodeRim.app" "$directory/captures" || capture_status=$?
if (( capture_status != 0 )) && [[ ! -f "$directory/captures/capture.json" ]]; then
  exit "$capture_status"
fi
comparison_status=0
python3 Scripts/rust_migration/settings-window/compare.py "$directory/captures" || comparison_status=$?
if (( capture_status != 0 )); then
  echo "Settings capture exited with $capture_status and comparison exited with $comparison_status" >&2
  exit "$capture_status"
fi
exit "$comparison_status"

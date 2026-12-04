#!/usr/bin/env bash
set -euo pipefail

# The runner signals this shell first. Terminate only this step's two process groups.
set -m
# shellcheck disable=SC2329  # Invoked by the INT and TERM traps.
cancel_setup() {
  for group in $(jobs -pr); do
    kill -TERM -- "-$group" 2>/dev/null || true
  done
  wait || true
  exit "$1"
}
trap 'cancel_setup 130' INT
trap 'cancel_setup 143' TERM
(
  device=$(xcrun simctl list devices available -j | jq -ec 'first(.devices | to_entries[] | select(.key | contains("iOS")) | .value[] | select(.name | startswith("iPhone")))')
  phone=$(jq -er '.udid | strings | select(length == 36 and test("^[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}$"; "i"))' <<< "$device")
  state=$(jq -er '.state | strings | select(length > 0)' <<< "$device")
  if [[ "$state" == Shutdown ]]; then
    xcrun simctl boot "$phone"
  fi
  echo "device=$phone" >> "$GITHUB_OUTPUT"
) &
simulator_setup=$!
rustup target add "$@" &
toolchain_setup=$!
toolchain_status=0
wait "$toolchain_setup" || toolchain_status=$?
wait "$simulator_setup"
exit "$toolchain_status"

#!/usr/bin/env bash
set -euo pipefail

# The runner signals this shell first. Terminate only this step's process groups.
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
# The compiled simulator cache excludes Cargo's registry. Resolve just the
# bridge while the device boots. A workspace fetch also pulls unrelated CLIs.
registry_setup=
if [[ ${GITHUB_JOB:-} == mobile-contracts ]]; then
  targets=()
  for target in "$@"; do targets+=(--target "$target"); done
  cargo tree --locked --manifest-path Rust/Cargo.toml --package coderim-accounting-bridge \
    "${targets[@]}" --edges normal,build --depth 0 >/dev/null &
  registry_setup=$!
fi

# Join every child even on failure. Preserve the simulator's error precedence.
status=0
if [[ -n "$registry_setup" ]]; then
  wait "$registry_setup" || status=$?
fi
wait "$toolchain_setup" || status=$?
# Cargo needs the SDK targets and registry, but can compile while simctl
# finishes. Use a separate job so cancellation reaches the compiler group.
if [[ -n "$registry_setup" && "$status" == 0 ]]; then
  cargo build --manifest-path Rust/Cargo.toml --locked --release --package coderim-accounting-bridge \
    "${targets[@]}" &
  wait "$!" || status=$?
fi
wait "$simulator_setup" || status=$?
exit "$status"

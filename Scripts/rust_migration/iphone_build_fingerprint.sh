#!/usr/bin/env bash
set -euo pipefail

# Capture the workflow input digest before the Simulator and rustup start.
if [[ ${IPHONE_CACHE_INPUT_HASH+x} ]]; then
    [[ "$IPHONE_CACHE_INPUT_HASH" =~ ^[0-9a-f]{64}$ ]] || { echo "Invalid iPhone cache input hash" >&2; exit 1; }
    echo "inputs=$IPHONE_CACHE_INPUT_HASH" >> "$GITHUB_OUTPUT"
fi

developer=$(xcode-select -p)
sdk=$(xcrun --sdk iphonesimulator --show-sdk-path)
xcode_version="$developer/../version.plist"
sdk_version="$sdk/System/Library/CoreServices/SystemVersion.plist"
if [[ -r "$xcode_version" && -r "$sdk_version" ]]; then
    # Both plists include the build number. Reading them avoids starting Xcode again.
    versions=$(shasum -a 256 "$xcode_version" "$sdk_version")
else
    xcode_build=$(xcodebuild -version)
    sdk_build=$(xcrun --sdk iphonesimulator --show-sdk-build-version)
    versions=$(printf '%s\n' "$xcode_build" "$sdk_build")
fi
rust=$(rustc -vV)
cargo_version=$(cargo -V)
workspace=$(pwd -P)
recipe=$(ruby Scripts/ci_workflow_recipe.rb .github/workflows/rust-migration.yml "$GITHUB_JOB")
environment=$(printf '%s\n' "$developer" "$sdk" "$versions" "$rust" "$cargo_version" \
    "$recipe" "$workspace" "$RUNNER_TEMP" "${CARGO_HOME:-$HOME/.cargo}" "${ImageVersion:-}" \
    "${RUNNER_ARCH:-}" "${TOOLCHAINS:-}" | shasum -a 256)
echo "fingerprint=${environment%% *}" >> "$GITHUB_OUTPUT"

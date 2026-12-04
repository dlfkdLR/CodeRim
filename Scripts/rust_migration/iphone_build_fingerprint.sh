#!/usr/bin/env bash
set -euo pipefail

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
# Hash the workflow with unrelated jobs removed. Keep YAML scalars as written,
# including strings such as "on" and "yes" that older YAML loaders coerce.
recipe=$(ruby -rpsych -rdigest -e '
    source = File.read(".github/workflows/rust-migration.yml")
    tree = Psych.parse_stream(source)
    fields = tree.children.fetch(0).root.children.each_slice(2).to_a
    recipe = source
    if fields.all? { |key, _| key.scalar? }
      jobs = fields.find { |key, _| key.value == "jobs" }&.last
      if jobs&.mapping?
        pairs = jobs.children.each_slice(2).to_a
        if pairs.all? { |key, _| key.scalar? && key.value != "<<" }
          selected = pairs.find { |key, _| key.value == ENV.fetch("GITHUB_JOB") } or abort "Missing workflow job"
          jobs.children.replace(selected)
          # An alias may refer to a definition in an omitted job.
          recipe = tree.yaml unless tree.any?(&:alias?)
        end
      end
    end
    print Digest::SHA256.hexdigest(recipe)
')
environment=$(printf '%s\n' "$developer" "$sdk" "$versions" "$rust" "$cargo_version" \
    "$recipe" "$workspace" "$RUNNER_TEMP" "${CARGO_HOME:-$HOME/.cargo}" "${ImageVersion:-}" \
    "${RUNNER_ARCH:-}" "${TOOLCHAINS:-}" | shasum -a 256)
echo "fingerprint=${environment%% *}" >> "$GITHUB_OUTPUT"

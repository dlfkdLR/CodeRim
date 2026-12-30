#!/usr/bin/env bash
set -euo pipefail

base=${1:-}
event=${2:-}
if [[ "$event" == workflow_dispatch || "$event" == release ]]; then
  base=
fi
windows=true
# The Windows Rust tests consume both v1 compatibility profiles and the
# shared benchmark generator. The second diff covers Markdown files that
# Rust embeds as build inputs regardless of the generic exclusion.
if [[ -n "$base" && ! "$base" =~ ^0+$ ]] &&
  git diff --quiet --no-renames "$base" HEAD -- \
    rust ':(exclude)rust/apple' ':(exclude)rust/platform/macos' ':(exclude)rust/platform/apple-bridge' \
    ':(exclude)rust/compat/baseline/macos/Reference.swift' \
    ':(exclude)rust/compat/baseline/macos/build-reference.sh' \
    ':(exclude)rust/compat/baseline/macos/verify.py' ':(exclude,glob)rust/**/*.md' \
    LICENSE NOTICE Scripts/verify_rust.py Tests/Scripts/rust_validation_tests.py \
    Tests/Scripts/ci_windows_changes_tests.py \
    Windows ':(exclude)Windows/README.md' ':(exclude)Windows/README.ko.md' \
    Sources/CodeRim/Resources/ProviderScripts Sources/CodeRimShared/CompanionProviderID.swift website/providers.js Tests/Fixtures .gitattributes \
    .github/workflows/windows.yml .github/actions/cargo-cache Scripts/ci_windows_changes.sh Scripts/ci_required_result.sh 2>/dev/null &&
  git diff --quiet --no-renames "$base" HEAD -- \
    rust/crates/mobile/README.md rust/crates/providers/README.md 2>/dev/null; then
  windows=false
fi
printf 'windows=%s\n' "$windows"

# Workflows also request the legacy and packaging scopes. Preserve the
# single-output interface for callers only asking about platform changes.
if [[ $# -gt 1 ]]; then
  dotnet=$windows
  packages=$windows
  if [[ "$event" == pull_request || "$event" == push ]]; then
    packages=false
    if [[ -n "$base" && ! "$base" =~ ^0+$ ]] &&
      git diff --quiet --no-renames "$base" HEAD -- Windows Tests/Fixtures \
        Sources/CodeRim/Resources/ProviderScripts Sources/CodeRimShared/CompanionProviderID.swift \
        ':(exclude)Windows/README.md' ':(exclude)Windows/README.ko.md' 2>/dev/null; then
      dotnet=false
    fi
  fi
  printf 'dotnet=%s\npackages=%s\n' "$dotnet" "$packages"
fi

#!/usr/bin/env bash
set -euo pipefail

base=${1:-}
macos=true
ios=true
release=true
if [[ -n "$base" && ! "$base" =~ ^0+$ ]] &&
  changes=$(git diff --name-only --no-renames "$base" HEAD -- . 2>/dev/null); then
  macos=false
  ios=false
  release=false
  # No rename detection: the deleted source must still select its original platform.
  while IFS= read -r path; do
    case "$path" in
      # Cargo includes these sources and test fixtures even on a Mac. Keep
      # them ahead of the ordinary Windows, website and Markdown exclusions.
      rust/crates/mobile/README.md) macos=true; ios=true; release=true ;;
      rust/crates/providers/README.md|rust/compat/baseline/windows/*.json|rust/compat/baseline/windows/usage.sql|rust/compat/baseline/windows/check.py|\
      Windows/src/CodeRim.Core/Resources/pricing.json|Windows/src/CodeRim.Core/Resources/providers.json|\
      Windows/src/CodeRim.Core/Services/UsageRepository.cs|Windows/src/CodeRim.Core/Services/InstallerUpdates.cs|\
      Windows/src/CodeRim.Windows/Assets/ProviderLogos/*|Windows/tests/cli_regression_tests.py|website/providers.js) macos=true ;;
      ''|Windows/*|docs/*|Documentation/*|website/*|MobileRelay/*|*.md|.github/workflows/windows*.yml) ;;
      rust/platform/windows/*|rust/compat/baseline/windows/*|rust/apps/update-worker/*) ;;
      rust/platform/macos/*|rust/compat/baseline/macos/*) macos=true; release=true ;;
      iOS/*) ios=true ;;
      Tests/CodeRimTests/*|Tests/CodeRimUsageCoreTests/*|Tests/CodeRimCompanionTests/*) macos=true ;;
      Sources/CodeRim/*|Sources/CodeRimUsageCore/*|Sources/CodeRimCLI/*|Sources/CodeRimClaudeBridge/*|Sources/ClaudeBridgeCore/*|Sources/CSQLite/*|Sources/CodeRimWidget/*|WidgetExtension/*|Assets/*)
        macos=true; release=true ;;
      *)
        # Shared inputs, build configuration and unknown paths fail open to every check.
        macos=true; ios=true; release=true ;;
    esac
  done <<< "$changes"
fi
if [[ $# -gt 1 ]]; then
  swift=$macos
  swift_ios=$ios
  if [[ "$2" == pull_request ]]; then
    release=false
    if [[ -n "$base" && ! "$base" =~ ^0+$ ]]; then
      if git diff --quiet --no-renames "$base" HEAD -- Sources Package.swift Package.resolved \
        Config Assets WidgetExtension 'Tests/CodeRim*' Tests/Fixtures Scripts/prepare_swift_dependencies.py \
        Tests/Scripts/swift_dependency_patch_tests.py .github/actions/swift-cache 2>/dev/null; then
        swift=false
      fi
      if git diff --quiet --no-renames "$base" HEAD -- iOS Sources/CodeRimShared Config Tests/Fixtures 2>/dev/null; then
        swift_ios=false
      fi
    fi
  fi
  printf 'swift=%s\nswift_ios=%s\n' "$swift" "$swift_ios"
fi
printf 'macos=%s\nios=%s\nrelease=%s\n' "$macos" "$ios" "$release"

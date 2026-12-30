#!/usr/bin/env bash
set -euo pipefail

base=${1:-}
event=${2:-}
# Full runs validate the whole checkout even if the tag already existed.
if [[ "$event" == workflow_dispatch || "$event" == release ]]; then
  base=
fi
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
      ''|Windows/*|docs/*|Documentation/*|website/*|MobileRelay/*|*.md|.github/workflows/windows*.yml|\
      Scripts/ci_windows_changes.sh|Tests/Scripts/ci_windows_changes_tests.py) ;;
      rust/platform/windows/*|rust/compat/baseline/windows/*|rust/apps/update-worker/*) ;;
      # The phone links apple-bridge, contracts, mobile and presentation.
      # Desktop binaries, Mac widgets and AppKit fixtures are separate.
      rust/platform/macos/*|rust/compat/baseline/macos/*|rust/apps/desktop/*|rust/apps/cli/*|\
      rust/apps/claude-bridge/*|rust/apple/Widgets/*|rust/apple/widget_sources.py|\
      rust/apple/Tests/HostSmoke.swift|rust/apple/Tests/WidgetSmoke.swift|rust/apple/Tests/widget_fixture.py)
        macos=true; release=true ;;
      iOS/*|rust/apple/Phone/*|rust/apple/PhoneShared/*|rust/apple/Live/*|rust/apple/ios.py|\
      rust/apple/phone_signing.py|rust/apple/Tests/Fixture.swift|rust/apple/Tests/Phone*Tests.swift)
        ios=true ;;
      # ios.py imports the Mac version and license helpers.
      rust/apple/mac_resources.py|rust/apple/macos.py) macos=true; ios=true; release=true ;;
      Sources/CodeRim/Resources/*|Assets/*|rust/apple/Mac/*|rust/apple/mac_*.py|Config/RustPreview.env)
        macos=true; release=true ;;
      *)
        # Shared inputs, build configuration and unknown paths fail open to every check.
        macos=true; ios=true; release=true ;;
    esac
  done <<< "$changes"
fi
if [[ $# -gt 1 ]]; then
  if [[ "$event" == workflow_dispatch ]]; then
    case "${3:-full}" in
      full) ;;
      macos) ios=false ;;
      iphone) macos=false; release=false ;;
      *) echo 'Unknown Apple suite' >&2; exit 2 ;;
    esac
  fi
  swift_ios=$ios
  if [[ "$event" == pull_request || "$event" == push ]]; then
    release=false
    if [[ -n "$base" && ! "$base" =~ ^0+$ ]]; then
      if git diff --quiet --no-renames "$base" HEAD -- iOS Sources/CodeRimShared Config Tests/Fixtures 2>/dev/null; then
        swift_ios=false
      fi
    fi
  fi
  printf 'swift_ios=%s\n' "$swift_ios"
fi
printf 'macos=%s\nios=%s\nrelease=%s\n' "$macos" "$ios" "$release"

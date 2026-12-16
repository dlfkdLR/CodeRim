#!/usr/bin/env bash
set -euo pipefail

base=${1:-}
macos=true
ios=true
release=true
if [[ -n "$base" && ! "$base" =~ ^0+$ ]] &&
  changes=$(git diff --name-only --no-renames --ignore-submodules=none "$base" HEAD -- . 2>/dev/null) &&
  { [[ -z "$changes" ]] || bash "$(dirname "${BASH_SOURCE[0]}")/ci_cargo_workspace_is_local.sh" "$base"; }; then
  macos=false
  ios=false
  release=false
  # No rename detection: the deleted source must still select its original platform.
  while IFS= read -r path; do
    case "$path" in
      ''|Windows/*|docs/*|Documentation/*|website/*|MobileRelay/*|*.md|.github/workflows/windows*.yml) ;;
      # The separate migration workflow runs this fixture on both Mac architectures.
      .github/workflows/rust-migration.yml|Scripts/rust_migration/pricing-contract/check.py) ;;
      # These probes run in the separate parity workflow. Keep the general
      # builds if its definition is missing or changes in the same push.
      Scripts/rust_migration/macos-status-menu/main.swift|Scripts/rust_migration/macos-status-menu/check.py|\
      Scripts/rust_migration/mobile-provider-search/SimulatorMeasurement.swift|\
      Scripts/rust_migration/benchmark_gui_idle.py|Scripts/rust_migration/restart-contract/check.py|\
      Scripts/rust_migration/restart-contract/main.swift|Scripts/rust_migration/restart-contract/recovery/main.swift)
        workflow=.github/workflows/rust-migration.yml
        if [[ ${GITHUB_EVENT_NAME:-} != push || ${GITHUB_REF:-} != refs/heads/migration/full-rust ]] ||
          ! git cat-file -e "HEAD:$workflow" 2>/dev/null ||
          ! git diff --quiet --no-renames "$base" HEAD -- "$workflow"; then
          macos=true; ios=true; release=true
        fi ;;
      # The native parity matrix always runs these Mac comparison drivers on both architectures.
      Scripts/rust_migration/apple_fixtures.py|Scripts/rust_migration/claude-tail-activity/check.py|\
      Scripts/rust_migration/claude-tail-activity/compare-projections.py|Scripts/rust_migration/claude-tail-activity/main.swift|\
      Scripts/rust_migration/claude-tail-activity/projections.swift) ;;
      # These drivers run against Windows CLI binaries in the migration workflow.
      Scripts/rust_migration/windows-cli/check.py|Scripts/rust_migration/windows-standalone/check.py|Scripts/rust_migration/windows-cli-host-size/check.py) ;;
      # Cargo discovers additional targets even when only the Apple packages are selected.
      Rust/windows-cli/src/bin|Rust/windows-cli/src/bin/*|Rust/windows-cli/src/lib.rs) macos=true; ios=true; release=true ;;
      Rust/windows-cli/src/*|Rust/windows-cli/version.rc.in|Rust/windows-cli/THIRD-PARTY-NOTICES.txt|Tests/Scripts/ci_windows_changes_tests.py) ;;
      # The macOS script checks parse every top-level Scripts/*.sh file.
      Scripts/ci_windows_changes.sh) macos=true ;;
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
printf 'macos=%s\nios=%s\nrelease=%s\n' "$macos" "$ios" "$release"

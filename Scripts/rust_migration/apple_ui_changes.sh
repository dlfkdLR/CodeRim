#!/usr/bin/env bash
set -euo pipefail

# Use the whole push or PR range. A new branch or unavailable base exercises both comparisons.
base=${1:-}
settings=true
search=true
if [[ -n "$base" && ! "$base" =~ ^0+$ ]] &&
    changes=$(git diff --name-only --no-renames "$base" HEAD -- .); then
    settings=false
    search=false
    while IFS= read -r path; do
        case "$path" in
            Sources/CodeRim/Settings/*|Sources/CodeRim/Providers/*SettingsView.swift|Sources/CodeRim/MenuBar/*|Rust/bridge/*/*settings_navigation*|Scripts/rust_migration/settings-window/*|Scripts/rust_migration/ui_comparison/*|Scripts/rust_migration/benchmark_gui_idle.py|Scripts/rust_migration/check_macos_data_rollback.py)
                settings=true ;;
            Sources/CodeRimShared/MobileModels.swift|iOS/CodeRimMobile/*|iOS/CodeRimMobileTests/MobileContractTests.swift|iOS/CodeRimMobileUITests/*|iOS/CodeRimMobile.xcodeproj/*|iOS/Config/*|Rust/bridge/*/*mobile_provider_search*|Scripts/rust_migration/mobile-provider-search/*)
                search=true ;;
            .github/workflows/rust-migration.yml|Scripts/rust_migration/apple_ui_changes.sh)
                settings=true
                search=true ;;
        esac
    done <<< "$changes"
fi
printf 'settings=%s\nsearch=%s\n' "$settings" "$search"

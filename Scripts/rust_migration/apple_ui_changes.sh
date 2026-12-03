#!/usr/bin/env bash
set -euo pipefail

# Use the whole push or PR range. A new branch or unavailable base exercises both comparisons.
base=${1:-}
settings=true
search=true
dashboard=true
resources=true
paths=$(mktemp)
trap 'rm -f "$paths"' EXIT
if [[ -n "$base" && ! "$base" =~ ^0+$ ]] &&
    git diff --name-only --no-renames -z "$base" HEAD -- . > "$paths"; then
    settings=false
    search=false
    dashboard=false
    resources=false
    while IFS= read -r -d '' path; do
        case "$path" in
            Sources/CodeRim/Settings/*|Sources/CodeRim/Providers/*SettingsView.swift|Sources/CodeRim/MenuBar/*|Rust/bridge/*/*settings_navigation*|Scripts/rust_migration/prepare_macos_comparison.sh|Scripts/rust_migration/settings-window/*|Scripts/rust_migration/ui_comparison/*|Scripts/rust_migration/benchmark_gui_idle.py|Scripts/rust_migration/check_macos_data_rollback.py)
                settings=true ;;
            Sources/CodeRimShared/MobileModels.swift|iOS/CodeRimMobile/*|iOS/CodeRimMobileTests/MobileContractTests.swift|iOS/CodeRimMobileUITests/*|iOS/CodeRimMobile.xcodeproj/*|iOS/Config/*|Rust/bridge/*/*mobile_provider_search*|Scripts/rust_migration/mobile-provider-search/*)
                search=true ;;
            .github/workflows/rust-migration.yml|Scripts/rust_migration/apple_ui_changes.sh)
                settings=true
                search=true ;;
        esac
        case "$path" in
            Rust/bridge/src/mobile*.rs|Rust/bridge/src/digest_text.rs|Rust/bridge/src/glyph_points.rs|Rust/bridge/src/glyph_artwork_common.bin|\
            Rust/bridge/include/module.modulemap|Rust/bridge/include/coderim_mobile.h|Rust/bridge/include/coderim_glyph_points.h|\
            Sources/CodeRimShared/MobileCredentialStore.swift|Sources/CodeRimShared/MobileModels.swift|Sources/CodeRimShared/MobileRelayClient.swift|\
            iOS/CodeRimMobile/*|iOS/CodeRimMobileUITests/*|iOS/CodeRimMobile.xcodeproj/*|iOS/Config/*|\
            .github/workflows/rust-migration.yml|Scripts/rust_migration/apple_ui_changes.sh)
                dashboard=true ;;
        esac
        case "$path" in
            Rust/windows-cli/*|Rust/tests/*|Rust/cli/tests/*|Rust/bridge/tests/*|Rust/widget/tests/*) ;;
            Sources/*|Assets/*|Config/*|Package.swift|Package.resolved|Rust/*|WidgetExtension/*|LICENSE|NOTICE|\
            Scripts/build*|Scripts/package*|Scripts/prepare_swift_dependencies.py|Scripts/ci_source_mtimes.py|Scripts/verify*|Scripts/sign_app.sh|\
            Scripts/rust_migration/apple.py|Scripts/rust_migration/benchmark_gui_idle.py|Scripts/rust_migration/mac_process_usage.c|\
            Scripts/rust_migration/check_macos_data_rollback.py|Scripts/rust_migration/prepare_macos_comparison.sh|\
            .github/actions/swift-cache/*|.github/workflows/rust-migration.yml|Scripts/rust_migration/apple_ui_changes.sh)
                resources=true ;;
        esac
    done < "$paths"
fi
printf 'settings=%s\nsearch=%s\ndashboard=%s\nresources=%s\n' "$settings" "$search" "$dashboard" "$resources"

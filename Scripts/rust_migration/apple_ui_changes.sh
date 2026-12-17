#!/usr/bin/env bash
set -euo pipefail

# Use the whole push or PR range. A new branch or unavailable base exercises all comparisons.
base=${1:-}
settings=true
recovery=true
search=true
dashboard=true
resources=true
paths=$(mktemp)
trap 'rm -f "$paths"' EXIT
if [[ -n "$base" && ! "$base" =~ ^0+$ ]] &&
    git diff --name-only --no-renames -z "$base" HEAD -- . > "$paths"; then
    settings=false
    recovery=false
    search=false
    dashboard=false
    resources=false
    while IFS= read -r -d '' path; do
        case "$path" in
            # The packaged app links the accounting bridge built from these Cargo inputs.
            Rust/Cargo.lock|Rust/Cargo.toml|Rust/bridge/Cargo.toml|\
            Sources/CodeRim/Settings/*|Sources/CodeRim/Providers/*SettingsView.swift|Sources/CodeRim/MenuBar/*|\
            Sources/CodeRim/App/AppPreferences.swift|Sources/CodeRim/App/UsageStore.swift|Sources/CodeRim/Domain/UsageProvider.swift|\
            Sources/CodeRim/App/UsageDisplayPolicy.swift|Sources/CodeRim/Utilities/TokenFormatter.swift|\
            Sources/CodeRim/Profile/AccountHistoryFooter.swift|Sources/CodeRim/Profile/ProfileUsageModels.swift|Sources/CodeRim/Profile/ProfileUsageStore.swift|\
            Sources/CodeRimUsageCore/UsageSnapshot.swift|Sources/CodeRimUsageCore/TokenUsage.swift|\
            Sources/CodeRim/Domain/AnalyticsModels.swift|Rust/bridge/src/analytics_calendar.rs|\
            Sources/CodeRim/Persistence/SQLiteDatabase.swift|Sources/CodeRim/Sources/CodexAnalyticsNames.swift|\
            Sources/CodeRim/Sources/CodexUsageCollector.swift|Rust/bridge/src/sqlite_project_sessions.rs|\
            Rust/bridge/src/sqlite_analytics*.rs|Rust/bridge/src/analytics_catalog.rs|\
            Rust/bridge/include/coderim_sqlite_analytics.h|Rust/bridge/include/coderim_storage_identity.h|\
            Tests/CodeRimTests/SettingsWindowControllerTests.swift|\
            Tests/CodeRimTests/SettingsLayoutTests.swift|Tests/CodeRimTests/UsageSettingsLayoutTests.swift|\
            Tests/CodeRimTests/AnalyticsMetricLayoutTests.swift|Tests/CodeRimTests/LayoutUsageIsolation.swift|\
            Rust/bridge/src/analytics_chart.rs|Rust/bridge/src/analytics_search.rs|\
            Rust/bridge/include/coderim_analytics_calendar.h|Rust/bridge/include/coderim_analytics_chart.h|\
            Rust/bridge/*/*settings_navigation*|Scripts/rust_migration/prepare_macos_comparison.sh|Scripts/rust_migration/settings-window/*|Scripts/rust_migration/ui_comparison/*|Scripts/rust_migration/benchmark_gui_idle.py|Scripts/rust_migration/check_macos_data_rollback.py)
                settings=true ;;
            # Both journeys restore a fixture account, apply snapshots and render shared Live Activity views.
            Sources/CodeRimShared/MobileModels.swift|Sources/CodeRimShared/MobileCredentialStore.swift|Sources/CodeRimShared/MobileRelayClient.swift|\
            iOS/CodeRimMobile/*|iOS/CodeRimMobileUITests/*|iOS/CodeRimMobile.xcodeproj/*|iOS/Config/*|\
            iOS/CodeRimLiveActivity/CodeRimActivityAttributes.swift|iOS/CodeRimLiveActivity/CodeRimLiveViews.swift|iOS/CodeRimLiveActivity/IslandNavigationIntent.swift|\
            Rust/bridge/src/mobile.rs|Rust/bridge/src/mobile_standalone.rs|Rust/bridge/src/mobile_selection.rs|Rust/bridge/src/digest_text.rs|\
            Rust/bridge/src/glyph_points.rs|Rust/bridge/src/glyph_artwork_common.bin|\
            Rust/bridge/include/module.modulemap|Rust/bridge/include/coderim_mobile.h|Rust/bridge/include/coderim_glyph_points.h)
                search=true
                dashboard=true ;;
            iOS/CodeRimMobileTests/MobileContractTests.swift|Rust/bridge/*/*mobile_provider_search*|Scripts/rust_migration/mobile-provider-search/*)
                search=true ;;
            Scripts/rust_migration/prepare_iphone_simulator.sh|Scripts/rust_migration/iphone_build_fingerprint.sh|Scripts/ci_workflow_recipe.rb)
                search=true
                dashboard=true ;;
            .github/workflows/rust-migration.yml|Scripts/rust_migration/apple_ui_changes.sh)
                settings=true
                search=true
                dashboard=true ;;
        esac
        case "$path" in
            Sources/CodeRim/Services/UpdateService.swift|Rust/bridge/src/macos_updater.rs|Rust/bridge/src/lib.rs|\
            Rust/bridge/include/coderim_updater.h|Rust/bridge/include/module.modulemap|Rust/bridge/Cargo.toml|\
            Rust/cli/src/main.rs|Rust/cli/src/restart.rs|Rust/cli/build.rs|Rust/cli/build-macos.sh|Rust/cli/Cargo.toml|Rust/Cargo.toml|Rust/Cargo.lock|\
            Assets/AppIcon.icns|Config/Info.plist|Config/Release.env|Package.swift|Package.resolved|Scripts/build_release.sh|Scripts/rust_migration/apple.py|\
            Scripts/rust_migration/restart-contract/*|Scripts/rust_migration/prepare_macos_comparison.sh|\
            .github/workflows/rust-migration.yml|Scripts/rust_migration/apple_ui_changes.sh)
                recovery=true ;;
        esac
        # Provider rows use the catalog, saved order and glyphs outside the Settings tree.
        # The common glyph sources also select both iPhone journeys above.
        case "$path" in
            Sources/CodeRim/Providers/ExtendedProviderCatalog.swift|Sources/CodeRim/Providers/ExtendedProviderGuides.swift|\
            Sources/CodeRim/Notch/NotchController.swift|Sources/CodeRim/Notch/NotchUsageStore.swift|\
            Sources/CodeRim/Notch/NotchProviderSelection.swift|Sources/CodeRim/Notch/ProviderOrder.swift|\
            Sources/CodeRim/Notch/NotchProviderCatalog.swift|Sources/CodeRim/Notch/ProviderGlyph.swift|Sources/CodeRim/Resources/ProviderLogos/*|\
            Rust/bridge/src/provider_order.rs|Rust/bridge/include/coderim_provider_order.h|\
            Rust/bridge/src/glyph_path.rs|Rust/bridge/src/glyph_points.rs|Rust/bridge/src/glyph_artwork_*.bin|\
            Rust/bridge/include/coderim_glyph_path.h|Rust/bridge/include/coderim_glyph_points.h)
                settings=true ;;
        esac
        case "$path" in
            Rust/bridge/src/mobile*.rs)
                dashboard=true ;;
            Scripts/rust_migration/ui_comparison/decode_rgba.c|Scripts/rust_migration/ui_comparison/pixels.py)
                search=true ;;
        esac
        case "$path" in
            Rust/windows-cli/*|Rust/tests/*|Rust/cli/tests/*|Rust/bridge/tests/*|Rust/widget/tests/*) ;;
            Sources/*|Assets/*|Config/*|Package.swift|Package.resolved|Rust/*|WidgetExtension/*|LICENSE|NOTICE|\
            Scripts/build*|Scripts/package*|Scripts/prepare_swift_dependencies.py|Scripts/ci_source_mtimes.py|Scripts/ci_workflow_recipe.rb|Scripts/verify*|Scripts/sign_app.sh|\
            Scripts/rust_migration/apple.py|Scripts/rust_migration/benchmark_gui_idle.py|Scripts/rust_migration/mac_process_usage.c|\
            Scripts/rust_migration/check_macos_resources.py|Scripts/rust_migration/release_checks/macos.py|\
            Scripts/rust_migration/check_macos_data_rollback.py|Scripts/rust_migration/prepare_macos_comparison.sh|\
            .github/actions/swift-cache/*|.github/workflows/rust-migration.yml|Scripts/rust_migration/apple_ui_changes.sh)
                resources=true ;;
        esac
    done < "$paths"
fi
printf 'settings=%s\nsearch=%s\ndashboard=%s\nresources=%s\n' "$settings" "$search" "$dashboard" "$resources"
printf 'recovery=%s\n' "$recovery"

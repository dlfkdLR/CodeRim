#!/usr/bin/env python3
"""Verify CI path selection with real commits in disposable Git repositories."""
import os
from pathlib import Path
import subprocess
import tempfile
import unittest


SCRIPT = Path(__file__).resolve().parents[2] / 'Scripts/ci_apple_changes.sh'


class AppleChangesTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix='coderim-apple-changes-')
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.env = dict(os.environ, GIT_CONFIG_GLOBAL=os.devnull, GIT_CONFIG_SYSTEM=os.devnull)
        self.git('init', '--quiet')
        self.git('config', 'user.name', 'CI fixture')
        self.git('config', 'user.email', 'ci@example.invalid')
        self.write('Sources/original.swift')
        self.commit()
        self.base = self.git('rev-parse', 'HEAD').strip()

    def git(self, *args):
        return subprocess.check_output(['git', *args], cwd=self.root, env=self.env, text=True)

    def write(self, name):
        path = self.root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text('fixture\n')

    def commit(self):
        self.git('add', '.')
        self.git('commit', '--quiet', '-m', 'fixture')

    def expect(self, value, base=None):
        result = subprocess.run(['bash', str(SCRIPT), *(base if base is not None else [self.base])],
                                cwd=self.root, env=self.env, capture_output=True, text=True, timeout=10)
        self.assertEqual(result.returncode, 0, result.stderr)
        values = value if isinstance(value, tuple) else (value, value, value)
        self.assertEqual(result.stdout, ''.join(f'{key}={str(selected).lower()}\n'
            for key, selected in zip(['macos', 'ios', 'release'], values)))

    def expect_settings_ui(self, shared=False, *, recovery=False):
        selector = SCRIPT.with_name('rust_migration') / 'apple_ui_changes.sh'
        output = subprocess.check_output(['bash', str(selector), self.base], cwd=self.root,
                                         env=self.env, text=True, timeout=10)
        phone = str(shared).lower()
        self.assertEqual(output, f'settings=true\nsearch={phone}\ndashboard={phone}\nresources=true\nrecovery={str(recovery).lower()}\n')

    def test_cargo_bridge_inputs_check_packaged_settings_and_recovery(self):
        for path in ('Rust/Cargo.lock', 'Rust/Cargo.toml', 'Rust/bridge/Cargo.toml'):
            with self.subTest(path=path):
                self.base = self.git('rev-parse', 'HEAD').strip()
                self.write(path)
                self.commit()
                self.expect_settings_ui(recovery=True)

    def test_provider_inputs_select_packaged_settings_independently(self):
        for path in ('Sources/CodeRim/Providers/ExtendedProviderCatalog.swift',
                     'Sources/CodeRim/Providers/ExtendedProviderGuides.swift',
                     'Sources/CodeRim/Notch/NotchController.swift',
                     'Sources/CodeRim/Notch/NotchUsageStore.swift',
                     'Sources/CodeRim/Notch/NotchProviderSelection.swift',
                     'Sources/CodeRim/Notch/ProviderOrder.swift',
                     'Sources/CodeRim/Notch/NotchProviderCatalog.swift',
                     'Sources/CodeRim/Notch/ProviderGlyph.swift',
                     'Sources/CodeRim/Resources/ProviderLogos/ProviderIcon-sample.svg',
                     'Rust/bridge/src/provider_order.rs', 'Rust/bridge/include/coderim_provider_order.h',
                     'Rust/bridge/src/glyph_path.rs', 'Rust/bridge/include/coderim_glyph_path.h',
                     'Rust/bridge/src/glyph_artwork_desktop.bin'):
            with self.subTest(path=path):
                self.write(path)
                self.commit()
                self.expect_settings_ui()
                self.base = self.git('rev-parse', 'HEAD').strip()

    def test_analytics_inputs_select_packaged_settings_independently(self):
        for path in ('Sources/CodeRim/Domain/AnalyticsModels.swift',
                     'Rust/bridge/src/analytics_calendar.rs', 'Rust/bridge/src/analytics_chart.rs',
                     'Rust/bridge/src/analytics_search.rs', 'Rust/bridge/include/coderim_analytics_calendar.h',
                     'Rust/bridge/include/coderim_analytics_chart.h'):
            with self.subTest(path=path):
                self.base = self.git('rev-parse', 'HEAD').strip()
                self.write(path)
                self.commit()
                self.expect_settings_ui()

    def test_shared_glyphs_keep_both_iphone_journeys_and_select_settings(self):
        for path in ('Rust/bridge/src/glyph_points.rs', 'Rust/bridge/src/glyph_artwork_common.bin',
                     'Rust/bridge/include/coderim_glyph_points.h'):
            with self.subTest(path=path):
                self.write(path)
                self.commit()
                self.expect_settings_ui(shared=True)
                self.base = self.git('rev-parse', 'HEAD').strip()

    def test_windows_cli_implementation_and_selector_tests_skip_apple_jobs(self):
        for path in ['Rust/windows-cli/src/main.rs', 'Rust/windows-cli/src/help.txt',
                     'Rust/windows-cli/version.rc.in', 'Rust/windows-cli/THIRD-PARTY-NOTICES.txt',
                     'Tests/Scripts/ci_windows_changes_tests.py']:
            self.write(path)
        self.commit()
        self.expect(False)

    def test_windows_selector_keeps_macos_shell_validation(self):
        self.write('Scripts/ci_windows_changes.sh')
        self.commit()
        self.expect((True, False, False))

    def test_windows_cli_discovered_targets_keep_workspace_validation(self):
        for path in ['Rust/windows-cli/src/bin/build.rs', 'Rust/windows-cli/src/bin/tool/main.rs',
                     'Rust/windows-cli/src/lib.rs']:
            with self.subTest(path=path):
                before = self.git('rev-parse', 'HEAD').strip()
                self.write(path)
                self.commit()
                self.expect(True, [before])

    def test_windows_cli_bin_directory_symlink_keeps_workspace_validation(self):
        path = self.root / 'Rust/windows-cli/src/bin'
        path.parent.mkdir(parents=True)
        path.symlink_to('..')
        self.commit()
        self.expect(True)

    def test_windows_cli_and_workspace_manifest_require_apple_checks(self):
        self.write('Rust/windows-cli/src/main.rs')
        self.write('Rust/windows-cli/Cargo.toml')
        self.commit()
        self.expect(True)

    def test_windows_only_diff_can_change_a_linked_apple_build_input(self):
        link = self.root / 'Rust/cli/src/bin'
        link.parent.mkdir(parents=True)
        link.symlink_to('../../../Windows/fixtures')
        self.write('Windows/fixtures/valid.rs')
        self.commit()
        self.base = self.git('rev-parse', 'HEAD').strip()
        self.expect(False)
        self.write('Windows/fixtures/build.rs')
        self.commit()
        self.expect(True)

    def test_gitlink_edit_is_visible_with_submodule_ignore_all(self):
        path = 'Rust/cli/src/bin'
        (self.root / '.gitmodules').write_text(f'[submodule "bins"]\n\tpath = {path}\n\tignore = all\n')
        self.git('add', '.gitmodules')
        self.git('update-index', '--add', '--cacheinfo', f'160000,{self.base},{path}')
        self.git('commit', '--quiet', '-m', 'register target directory')
        self.base = self.git('rev-parse', 'HEAD').strip()
        self.git('update-index', '--cacheinfo', f'160000,{self.base},{path}')
        self.git('commit', '--quiet', '-m', 'advance target directory')
        self.expect(True)

    def test_unchanged_checkout_skips_apple_jobs(self):
        self.expect(False)

    def test_documentation_and_nonapple_trees_skip_apple_jobs(self):
        for path in ['docs/guide.md', 'Documentation/reference.md', 'website/app.js',
                     'MobileRelay/src/http.mjs', 'README.md', 'Sources/README.md']:
            self.write(path)
        self.commit()
        self.expect(False)

    def test_windows_and_its_workflows_skip_apple_jobs(self):
        for path in ['Windows/src/App.cs', '.github/workflows/windows.yml',
                     '.github/workflows/windows-desktop-probe.yml']:
            self.write(path)
        self.commit()
        self.expect(False)

    def test_pricing_parity_workflow_and_driver_skip_ordinary_apple_jobs(self):
        self.write('.github/workflows/rust-migration.yml')
        self.write('Scripts/rust_migration/pricing-contract/check.py')
        self.commit()
        self.expect(False)
        self.write('Sources/CodeRim/Pricing/CostEstimator.swift')
        self.commit()
        self.expect((True, False, True))

    def test_mac_parity_orchestration_skips_ordinary_builds_and_preserves_product_inputs(self):
        for path in ['apple_fixtures.py', 'claude-tail-activity/check.py',
                     'claude-tail-activity/compare-projections.py', 'claude-tail-activity/main.swift',
                     'claude-tail-activity/projections.swift']:
            with self.subTest(path=path):
                before = self.git('rev-parse', 'HEAD').strip()
                self.write('Scripts/rust_migration/' + path)
                self.commit()
                self.expect(False, [before])
        self.write('iOS/CodeRimMobile/MobileAppModel.swift')
        self.commit()
        self.expect((False, True, False))
        self.write('Scripts/rust_migration/apple.py')
        self.commit()
        self.expect(True)

    def test_resource_check_changes_select_native_mac_measurements(self):
        selector = SCRIPT.with_name('rust_migration') / 'apple_ui_changes.sh'
        for path in ['check_macos_resources.py', 'release_checks/macos.py']:
            with self.subTest(path=path):
                before = self.git('rev-parse', 'HEAD').strip()
                self.write('Scripts/rust_migration/' + path)
                self.commit()
                result = subprocess.check_output(['bash', str(selector), before], cwd=self.root,
                                                 env=self.env, text=True, timeout=10)
                self.assertIn('resources=true', result.splitlines())

    def test_mac_probe_pushes_keep_their_native_parity_jobs(self):
        self.env.update(GITHUB_EVENT_NAME='push', GITHUB_REF='refs/heads/migration/full-rust')
        self.write('.github/workflows/rust-migration.yml')
        self.commit()
        selector = SCRIPT.with_name('rust_migration') / 'apple_ui_changes.sh'
        for path in ['benchmark_gui_idle.py', 'restart-contract/check.py',
                     'restart-contract/main.swift', 'restart-contract/recovery/main.swift']:
            with self.subTest(path=path):
                before = self.git('rev-parse', 'HEAD').strip()
                self.write('Scripts/rust_migration/' + path)
                self.commit()
                self.expect(False, [before])
                result = subprocess.check_output(['bash', str(selector), before], cwd=self.root,
                                                 env=self.env, text=True, timeout=10)
                flags = dict(line.split('=') for line in result.splitlines())
                if path == 'benchmark_gui_idle.py':
                    self.assertEqual((flags['settings'], flags['resources']), ('true', 'true'))
                else:
                    self.assertEqual(flags['recovery'], 'true')

    def test_menu_and_phone_drivers_keep_their_parity_checks_on_migration_pushes(self):
        self.env.update(GITHUB_EVENT_NAME='push', GITHUB_REF='refs/heads/migration/full-rust')
        workflow = '.github/workflows/rust-migration.yml'
        self.write(workflow)
        self.commit()
        self.base = self.git('rev-parse', 'HEAD').strip()
        for name in ['macos-status-menu/main.swift', 'macos-status-menu/check.py',
                     'mobile-provider-search/SimulatorMeasurement.swift']:
            with self.subTest(driver=name):
                before = self.git('rev-parse', 'HEAD').strip()
                self.write('Scripts/rust_migration/' + name)
                self.commit()
                self.expect(False, [before])
                self.env.update(GITHUB_EVENT_NAME='pull_request', GITHUB_REF='refs/pull/1/merge')
                self.expect(True, [before])
                self.env.update(GITHUB_EVENT_NAME='push', GITHUB_REF='refs/heads/migration/full-rust')
        # Both status-menu jobs run on every migration push. The simulator is conditional.
        selector = SCRIPT.with_name('rust_migration') / 'apple_ui_changes.sh'
        flags = subprocess.check_output(['bash', str(selector), self.base], cwd=self.root,
                                        env=self.env, text=True, timeout=10)
        self.assertIn('search=true', flags.splitlines())
        self.write('Tests/CodeRimTests/SettingsLayoutTests.swift')
        self.write('iOS/CodeRimMobileUITests/MobileUITests.swift')
        self.commit()
        self.expect((True, True, False))
        (self.root / workflow).write_text('different workflow')
        self.commit()
        self.expect(True)

    def test_mac_probe_filter_is_limited_to_migration_pushes(self):
        self.write('.github/workflows/rust-migration.yml')
        self.commit()
        self.base = self.git('rev-parse', 'HEAD').strip()
        self.write('Scripts/rust_migration/restart-contract/check.py')
        self.commit()
        for event, ref in [('push', 'refs/heads/main'), ('pull_request', 'refs/pull/1/merge'),
                           ('workflow_dispatch', 'refs/heads/migration/full-rust'), ('', '')]:
            with self.subTest(event=event, ref=ref):
                self.env.update(GITHUB_EVENT_NAME=event, GITHUB_REF=ref)
                self.expect(True)
        self.env.update(GITHUB_EVENT_NAME='push', GITHUB_REF='refs/heads/migration/full-rust')
        self.write('Sources/CodeRim/Services/UpdateService.swift')
        self.commit()
        self.expect((True, False, True))
        self.write('Scripts/rust_migration/restart-contract/new-input.py')
        self.commit()
        self.expect(True)

    def test_mac_probe_requires_an_existing_unchanged_parity_workflow(self):
        self.env.update(GITHUB_EVENT_NAME='push', GITHUB_REF='refs/heads/migration/full-rust')
        workflow = '.github/workflows/rust-migration.yml'
        self.write('Scripts/rust_migration/benchmark_gui_idle.py')
        self.commit()
        self.expect(True)
        self.write(workflow)
        self.commit()
        self.expect(True)
        self.base = self.git('rev-parse', 'HEAD').strip()
        self.write('Scripts/rust_migration/restart-contract/main.swift')
        (self.root / workflow).write_text('changed\n')
        self.commit()
        self.expect(True)
        (self.root / workflow).unlink()
        self.commit()
        self.expect(True)

    def test_windows_cli_parity_drivers_skip_ordinary_apple_jobs(self):
        for directory in ['windows-cli', 'windows-standalone', 'windows-cli-host-size']:
            with self.subTest(directory=directory):
                before = self.git('rev-parse', 'HEAD').strip()
                self.write(f'Scripts/rust_migration/{directory}/check.py')
                self.commit()
                self.expect(False, [before])
        self.write('iOS/CodeRimMobile/MobileAppModel.swift')
        self.commit()
        self.expect((False, True, False))

    def test_mixed_apple_and_docs_changes_run_apple_jobs(self):
        self.write('docs/guide.md')
        self.write('Sources/new.swift')
        self.commit()
        self.expect(True)

    def test_apple_file_moved_to_windows_still_runs_apple_jobs(self):
        (self.root / 'Windows').mkdir()
        self.git('mv', 'Sources/original.swift', 'Windows/original.swift')
        self.commit()
        self.assertTrue(self.git('diff', '--name-status', '--find-renames', self.base, 'HEAD').startswith('R100\t'))
        self.expect(True)

    def test_shared_and_unknown_paths_run_apple_jobs(self):
        for path in ['Tests/Fixtures/pairing.txt', '.gitattributes', 'Package.swift', 'Package.resolved',
                     'Sources/CodeRimShared/MobileModels.swift', 'Config/Info.plist',
                     'Sources/Shared.swift', 'Scripts/test.sh', '.github/workflows/ci.yml', 'unknown/source.txt']:
            with self.subTest(path=path):
                self.git('reset', '--hard', '--quiet', self.base)
                self.write(path)
                self.commit()
                self.expect(True)

    def test_ios_changes_select_only_ios(self):
        for path in ['iOS/CodeRimMobile/MobileAppModel.swift', 'iOS/CodeRimLiveActivity/CodeRimLiveViews.swift',
                     'iOS/CodeRimMobileTests/MobileContractTests.swift', 'iOS/generate_project.py',
                     'iOS/Config/CodeRimMobile-Info.plist', 'iOS/CodeRimMobile.xcodeproj/project.pbxproj']:
            with self.subTest(path=path):
                self.git('reset', '--hard', '--quiet', self.base)
                self.write(path)
                self.commit()
                self.expect((False, True, False))

    def test_mac_runtime_changes_select_tests_and_release(self):
        for path in ['Sources/CodeRim/Notch/NotchViewModel.swift', 'Sources/CodeRimUsageCore/TokenUsage.swift',
                     'Sources/CodeRimCLI/main.swift', 'Sources/CodeRimClaudeBridge/main.swift',
                     'Sources/ClaudeBridgeCore/ClaudeRateLimitCodec.swift', 'Sources/CSQLite/module.modulemap',
                     'Sources/CodeRimWidget/CodeRimWidget.swift', 'WidgetExtension/CodeRimWidget.xcodeproj/project.pbxproj',
                     'Assets/AppIcon.icns']:
            with self.subTest(path=path):
                self.git('reset', '--hard', '--quiet', self.base)
                self.write(path)
                self.commit()
                self.expect((True, False, True))

    def test_mac_test_changes_skip_ios_and_release(self):
        for path in ['Tests/CodeRimTests/Providers/ProviderMatrixTests.swift',
                     'Tests/CodeRimUsageCoreTests/UsageCoreTests.swift',
                     'Tests/CodeRimCompanionTests/CompanionTests.swift']:
            with self.subTest(path=path):
                self.git('reset', '--hard', '--quiet', self.base)
                self.write(path)
                self.commit()
                self.expect((True, False, False))

    def test_mixed_platform_changes_select_both_and_release(self):
        self.write('Sources/CodeRim/Notch/NotchViewModel.swift')
        self.write('iOS/CodeRimMobile/MobileAppModel.swift')
        self.commit()
        self.expect(True)

    def test_deleted_or_moved_files_keep_the_original_platform_checks(self):
        for path, expected in [('iOS/CodeRimMobile/App.swift', (False, True, False)),
                               ('Sources/CodeRim/App.swift', (True, False, True)),
                               ('Sources/CodeRimShared/MobileModels.swift', (True, True, True))]:
            for moved in [False, True]:
                with self.subTest(path=path, moved=moved):
                    self.git('reset', '--hard', '--quiet', self.base)
                    self.write(path)
                    self.commit()
                    original = self.git('rev-parse', 'HEAD').strip()
                    if moved:
                        self.write('Windows/placeholder.txt')
                        self.git('mv', path, 'Windows/moved.swift')
                    else:
                        self.git('rm', path)
                    self.commit()
                    self.expect(expected, [original])

    def test_missing_or_zero_base_runs_all_jobs(self):
        for base in [[], [''], ['0'], ['0' * 40]]:
            with self.subTest(base=base):
                self.expect(True, base)

    def test_invalid_or_unavailable_base_runs_all_jobs(self):
        for base in ['not-a-revision', 'f' * 40]:
            with self.subTest(base=base):
                self.expect(True, [base])


if __name__ == '__main__':
    unittest.main()

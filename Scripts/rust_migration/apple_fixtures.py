"""Run the native differential fixtures selected by apple.py check."""
from concurrent.futures import ThreadPoolExecutor
import json
import os
from pathlib import Path
import platform
import subprocess

ROOT = Path(__file__).resolve().parents[2]
RUST = ROOT / "Rust"
CORE = ROOT / "Sources/CodeRimUsageCore"


def compare_usage_fixtures(work, archive, parallel=False):
    shared = ["TokenUsage", "UsageSnapshot", "CodexTokenObservation", "UsageNormalizer", "RustUsageNormalizer"]
    parser = ["UsageEvent", "CodexJSONLParser", "RustCodexTokenParser"]
    # Each fixture links a fresh module. Compile its sources together once.
    command = ["swiftc", "-target", f"{platform.machine()}-apple-macosx14.0", "-swift-version", "6",
               "-whole-module-optimization",
               "-O", "-warnings-as-errors", "-Xlinker", "-fatal_warnings", "-package-name", "CodeRim",
               *[str(CORE / (name + ".swift")) for name in shared]]
    fixtures = ROOT / "Tests/Fixtures"
    suites = (("swift-contract", "usage-normalization-v1.json", []),
              ("parser-contract", "codex-token-parser-v1.json", parser))

    backends = (("swift", []), ("rust", ["-D", "CODERIM_RUST_ACCOUNTING",
                                         "-I", str(RUST / "bridge/include"), str(archive)]))

    def build(case, backend):
        suite, filename, additional_sources = case
        name, flags = backend
        driver = Path(__file__).parent / suite / "main.swift"
        sources = [CORE / (stem + ".swift") for stem in additional_sources]
        binary = work / f"{suite}-{name}"
        subprocess.run([*command, *sources, str(driver), *flags, "-o", str(binary)], check=True)
        try:
            return subprocess.check_output([str(binary), str(fixtures / filename)])
        finally:
            binary.unlink()

    def verify(suite, swift, rust):
        if swift != rust:
            raise SystemExit(f"{suite}: mismatch between Swift and Rust.")
        print(f"{suite}: {len(json.loads(swift))} records matched including timestamp bits.")

    if not parallel:
        for case in suites:
            verify(case[0], *(build(case, backend) for backend in backends))
        return

    # Start both parser builds first. They take longest and have independent output paths.
    with ThreadPoolExecutor(max_workers=2) as pool:
        pairs = {case[0]: [pool.submit(build, case, backend) for backend in backends]
                 for case in reversed(suites)}
        failures = []
        for suite, _, _ in suites:
            try:
                verify(suite, *(future.result() for future in pairs[suite]))
            except (Exception, SystemExit) as error:
                # Preserve the other fixture's result even if its peer failed.
                failures.append(error)
        if failures:
            raise failures[0]


def run_fixtures(suites, compare, parallel_suites):
    if parallel_suites:
        with ThreadPoolExecutor(max_workers=2) as pool:
            for _ in pool.map(compare, parallel_suites):
                pass
    for suite in suites:
        if suite not in parallel_suites:
            compare(suite)


def compare_usage(work, archive, parallel=False):
    compare_usage_fixtures(work, archive, parallel)
    suites = (
        "pricing-contract", "cost-display", "claude-parser-contract", "analytics-chart-contract",
        "settings-session-rank", "notch-card-contract", "opencode-activity-contract",
        "line-breaks-contract", "activity-distribution", "quota-window", "transcript-contract",
        "threshold-contract", "analytics-calendar", "window-placement", "notch-cursor", "turn-activity",
        "log-timestamp", "provider-order", "provider-refresh-order", "copilot-quota", "ollama-quota",
        "ollama-local", "app-server-response", "glyph-render", "activity-fields", "notch-viewport",
        "desktop-mobile-order", "companion-export",
    )

    def compare(suite):
        subprocess.run(["python3", Path(__file__).parent / suite / "check.py",
                        "--archive", archive], check=True)

    independent = ()
    if parallel:
        # These fixture drivers use private temporary directories and do not share
        # a window, preferences, or a timed performance comparison. All new
        # drivers remain serial until their process and filesystem use is checked.
        independent = (
            "notch-viewport", "pricing-contract", "cost-display", "claude-parser-contract", "line-breaks-contract",
            "quota-window", "threshold-contract", "analytics-calendar", "log-timestamp",
            "copilot-quota", "ollama-quota", "activity-fields", "provider-order", "provider-refresh-order",
            "analytics-chart-contract", "settings-session-rank", "activity-distribution", "app-server-response",
            "opencode-activity-contract", "transcript-contract", "turn-activity", "ollama-local", "desktop-mobile-order",
        )
    run_fixtures(suites, compare, independent)

def compare_widgets(work, archive, parallel):
    release = "14c332b30fd35cd266b40a4f9384b4b065b63707"
    source = work / "published-widget"
    shared = Path("Sources/CodeRimShared")
    (source / shared).mkdir(parents=True)
    for name in ("CompanionSnapshot.swift", "CompanionSnapshotFile.swift"):
        path = shared / name
        (source / path).write_bytes(subprocess.check_output(["git", "show", f"{release}:{path}"], cwd=ROOT))

    def compare(suite):
        subprocess.run(["python3", Path(__file__).parent / suite / "check.py", "--archive", archive,
                        "--reference-source", source], check=True)

    suites = ("widget-contract", "widget-history")
    run_fixtures(suites, compare, suites if parallel else ())


def compare_storage(work, archive, parallel=False):
    module_cache = work / "storage-modules"
    module_cache.mkdir(mode=0o700)
    environment = {**os.environ, "CODERIM_STORAGE_MODULE_CACHE": str(module_cache)}
    suites = (
        "storage-identity-contract", "macos-session-groups", "macos-thread-catalog",
        "analytics-db-contract", "notch-family-totals", "sqlite-import-policy", "analytics-catalog-join",
        "source-discovery", "session-watcher", "sqlite-event-import", "sqlite-checkpoint",
        "sqlite-session-counter", "statistics-bounds", "snapshot-quality", "sqlite-legacy-ids",
        "sqlite-schema-runtime", "sqlite-history-maintenance", "source-fingerprint", "import-selection",
        "claude-monitor-poll", "session-completion", "usage-refresh",
    )

    def compare(suite):
        subprocess.run(["python3", Path(__file__).parent / suite / "check.py",
                        "--archive", archive], env=environment, check=True)

    # These drivers compare deterministic output in private directories. Their
    # optional timing modes are disabled here. Lock, watcher and deadline checks
    # run after the workers finish.
    independent = (
        # Start the three-version snapshot comparison alongside the legacy schema
        # driver. Only the former builds the shared usage module on a cold run.
        "snapshot-quality", "sqlite-legacy-ids", "storage-identity-contract", "macos-session-groups",
        "import-selection", "session-completion", "source-fingerprint", "analytics-catalog-join",
        "sqlite-checkpoint", "statistics-bounds",
        "macos-thread-catalog", "analytics-db-contract",
    ) if parallel else ()
    run_fixtures(suites, compare, independent)

    subprocess.run(["python3", Path(__file__).parent / "source-read-snapshot/check.py",
                    "--archive", archive, "--arch", platform.machine()], env=environment, check=True)
    subprocess.run(["python3", Path(__file__).parent / "usage-snapshot-read/check.py",
                    "--archive", archive, "--arch", platform.machine()], env=environment, check=True)
    subprocess.run(["python3", Path(__file__).parent / "cli-link-install/check.py",
                    "--archive", archive, "--arch", platform.machine()], env=environment, check=True)
    subprocess.run(["python3", Path(__file__).parent / "claude-tail-activity/compare-projections.py",
                    "--archive", archive, "--arch", platform.machine(), "--include-activity"], env=environment, check=True)
    subprocess.run(["python3", Path(__file__).parent / "companion-providers/check.py", "--archive", archive], env=environment, check=True)

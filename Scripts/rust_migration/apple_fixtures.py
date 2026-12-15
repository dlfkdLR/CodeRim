"""Run the native differential fixtures selected by apple.py check."""
from concurrent.futures import ThreadPoolExecutor
import json
import os
from pathlib import Path
import platform
import subprocess
import time
import traceback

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


def run_fixtures(suites, compare, parallel_suites, *, workers=2):
    if not parallel_suites:
        for suite in suites:
            compare(suite)
        return

    def timed(suite):
        # Completion order alone cannot tell which concurrent driver took time.
        # Only log the fixed suite name or script path, never arguments or inputs.
        name = suite if isinstance(suite, str) else suite[0]
        start = time.monotonic()
        compare(suite)
        return f"Fixture {name} completed in {time.monotonic() - start:.3f}s"

    def report(line):
        # Write on the collecting thread. A closed CI log must not turn a
        # successful comparison into the first failure.
        try:
            print(line, flush=True)
        except (OSError, ValueError):
            pass

    # Draining map() stops at the first exception and cancels queued work.
    # Finish each comparison and report every error before failing the job.
    failures = []
    with ThreadPoolExecutor(max_workers=workers) as pool:
        pending = [pool.submit(timed, suite) for suite in parallel_suites]
        for future in pending:
            try:
                report(future.result())
            except Exception as error:
                failures.append(error)
    for suite in suites:
        if suite not in parallel_suites:
            try:
                report(timed(suite))
            except Exception as error:
                failures.append(error)
    # Preserve the first error's type and traceback on all host Python versions.
    for extra in failures[1:]:
        traceback.print_exception(type(extra), extra, extra.__traceback__)
    if failures:
        raise failures[0]


def compare_usage(work, archive, widget_archive, parallel=False):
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

    widgets = ("widget-contract", "widget-history")
    published = published_widget_source(work)

    def compare(suite):
        options = (["--archive", widget_archive, "--reference-source", published]
                   if suite in widgets else ["--archive", archive])
        subprocess.run(["python3", Path(__file__).parent / suite / "check.py", *options], check=True)

    independent = ()
    if parallel:
        # These fixture drivers use private temporary directories and do not share
        # a window, preferences, or a timed performance comparison. All new
        # drivers remain serial until their process and filesystem use is checked.
        # Glyphs and card text draw into private bitmaps. Keep the panel
        # probes and concurrent companion file publishers outside this pool.
        independent = (
            "glyph-render", "notch-card-contract", "notch-viewport", "pricing-contract", "cost-display",
            # Both widget drivers read the same immutable reference sources.
            # Their generated data, binaries and output directories are private.
            "widget-history", "widget-contract", "claude-parser-contract", "line-breaks-contract",
            # Start the longer transcript and ordering checks before the short
            # responses so workers have work near the end of the queue.
            "quota-window", "transcript-contract", "threshold-contract", "analytics-calendar", "log-timestamp",
            "copilot-quota", "ollama-quota", "activity-fields", "desktop-mobile-order",
            "provider-order", "provider-refresh-order", "analytics-chart-contract",
            "settings-session-rank", "activity-distribution", "turn-activity",
            "opencode-activity-contract", "app-server-response", "ollama-local",
        )
    # Limit concurrent drivers, not the number of child processes or threads.
    # The independent storage group still uses two drivers.
    workers = 3 if (os.cpu_count() or 1) >= 3 else 2
    run_fixtures(suites + widgets, compare, independent, workers=workers)


def published_widget_source(work):
    release = "14c332b30fd35cd266b40a4f9384b4b065b63707"
    source = work / "published-widget"
    shared = Path("Sources/CodeRimShared")
    (source / shared).mkdir(parents=True)
    for name in ("CompanionSnapshot.swift", "CompanionSnapshotFile.swift"):
        path = shared / name
        (source / path).write_bytes(subprocess.check_output(["git", "show", f"{release}:{path}"], cwd=ROOT))
    return source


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
    # optional timing modes are disabled here. Migration races, watcher and deadline checks
    # run after the workers finish.
    independent = (
        # Start the three-version snapshot comparison alongside the legacy schema
        # driver. Only the former builds the shared usage module on a cold run.
        "snapshot-quality", "sqlite-legacy-ids",
        # The monitor owns its registry and PID. Only the parent read time is fixed.
        # Queue its four builds early. Its optional CPU benchmark is not enabled.
        "claude-monitor-poll", "storage-identity-contract", "macos-session-groups",
        # Maintenance uses a private WAL and can overlap the catalog reader.
        # Leave short checks for the last available worker.
        "import-selection", "sqlite-history-maintenance", "analytics-catalog-join",
        "sqlite-checkpoint", "statistics-bounds",
        "macos-thread-catalog", "analytics-db-contract",
        # Each database lives in its own directory. The counter and import
        # drivers share only immutable compiled modules. Discovery reads
        # private APFS fixtures before the separate FSEvents comparison.
        "sqlite-session-counter", "sqlite-event-import", "source-discovery",
        "notch-family-totals", "session-completion", "source-fingerprint",
    ) if parallel else ()
    run_fixtures(suites, compare, independent)

    def run_driver(driver):
        path, *flags = driver
        subprocess.run(["python3", Path(__file__).parent / path, "--archive", archive, *flags],
                       env=environment, check=True)

    arch = platform.machine()
    run_driver(("source-read-snapshot/check.py", "--arch", arch))
    run_driver(("usage-snapshot-read/check.py", "--arch", arch))

    # Only the private, untimed drivers can overlap. Keep both pressure tests above serial.
    links = ("cli-link-install/check.py", "--arch", arch)
    activity = ("claude-tail-activity/compare-projections.py", "--arch", arch, "--include-activity")
    providers = ("companion-providers/check.py",)
    run_fixtures((links, activity, providers), run_driver, (activity, providers, links) if parallel else ())

#!/usr/bin/env python3
"""Check the macOS host boundary or build an isolated universal migration candidate."""
import argparse
import ctypes
from concurrent.futures import ThreadPoolExecutor
import errno
import hashlib
import json
import os
import platform
import shutil
from pathlib import Path
import re
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[2]
RUST = ROOT / "Rust"
CORE = ROOT / "Sources/CodeRimUsageCore"
TARGET = Path(os.environ.get("CARGO_TARGET_DIR", RUST / "target")).resolve()
ARCHIVE = "libcoderim_accounting_bridge.a"


def build_library_slices(package, triples):
    command = ["cargo", "build", "--manifest-path", str(RUST / "Cargo.toml"),
               "--locked", "--release", "--target-dir", str(TARGET), "-p", package]
    env = {**os.environ, "MACOSX_DEPLOYMENT_TARGET": "14.0"}
    if triples:
        # The bundle ships stripped. Retain source locations in the companion dSYM.
        env["CARGO_PROFILE_RELEASE_DEBUG"] = "line-tables-only"
    for triple in triples:
        command.extend(["--target", triple])
    subprocess.run(command, check=True, env=env)
    name = "lib" + package.replace("-", "_") + ".a"
    return [TARGET / triple / "release" / name for triple in triples or ("",)]


def build_library(triple=None, package="coderim-accounting-bridge"):
    return build_library_slices(package, (triple,) if triple else ())[0]


def build_universal_library(output, package):
    slices = build_library_slices(package, ("aarch64-apple-darwin", "x86_64-apple-darwin"))
    subprocess.run(["lipo", "-create", *slices, "-output", output], check=True)


def swift_options(command):
    options = []
    forwarded = {name: [] for name in ("-Xswiftc", "-Xcc", "-Xcxx", "-Xlinker",
                                        "-Xbuild-tools-swiftc", "-Xmanifest", "-Xxcbuild")}
    arguments = iter(command)
    for argument in arguments:
        name, equals, value = argument.partition("=")
        if name in forwarded:
            forwarded[name].append(value if equals else next(arguments, ""))
        else:
            options.append(argument)
    return options, forwarded


def swift_architectures(options):
    parser = argparse.ArgumentParser(add_help=False, allow_abbrev=False)
    parser.add_argument("--arch", action="append", default=[])
    parser.add_argument("--triple")
    targets, _ = parser.parse_known_args(options)
    arches = targets.arch
    if targets.triple:
        match = re.fullmatch(r"(arm64|x86_64)-apple-(?:darwin|macosx?)[0-9.]*", targets.triple)
        if not match or arches:
            raise ValueError("Select macOS arm64/x86_64 using either --triple or --arch")
        arches = [match[1]]
    arches = sorted(set(arches or [platform.machine()]))
    if any(arch not in ("arm64", "x86_64") for arch in arches):
        raise ValueError("The macOS bridge supports arm64 and x86_64")
    return arches


def pin_link_archive(source, cache):
    # SwiftPM and Xcode can reuse a link result when a manual input has the
    # previous timestamp. The immutable name describes the bytes actually copied.
    if cache.is_symlink():
        raise ValueError("The build must own its native archive cache")
    cache.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=cache) as staging:
        staged = Path(staging) / "input.a"
        digest = hashlib.sha256()
        with Path(source).open("rb") as incoming, staged.open("wb") as outgoing:
            for block in iter(lambda: incoming.read(1024 * 1024), b""):
                digest.update(block)
                outgoing.write(block)
        archive = cache / (digest.hexdigest() + ".a")
        if archive.is_symlink():
            raise ValueError("Cached native archive cannot be a link")
        if archive.exists():
            verified = hashlib.sha256()
            with archive.open("rb") as existing:
                for block in iter(lambda: existing.read(1024 * 1024), b""):
                    verified.update(block)
            if digest.digest() == verified.digest():
                return archive
        staged.chmod(0o444)
        staged.replace(archive)
        return archive


def swift_bridge_command(command, scratch):
    flags = swift_bridge_flags(command, scratch)
    result = list(command)
    # Preserve both spellings and unrelated forwarded arguments. Resolve relative
    # link inputs against the same package directory passed to the Swift process.
    i = 0
    while i < len(result):
        option, equals, value = result[i].partition("=")
        if option in ("-Xlinker", "-Xswiftc"):
            if not equals:
                i += 1
                if i == len(result):
                    break
                value = result[i]
            if not value.startswith("-") and value.endswith(".a") and (ROOT / value).is_file():
                stable = pin_link_archive(ROOT / value, scratch / "rust-bridge")
                result[i] = (option + "=" if equals else "") + str(stable)
        i += 1
    return [*result, *flags]


def swift_bridge_flags(command, scratch):
    options, forwarded = swift_options(command)
    if any(option in options for option in ("--help", "-h", "--version", "--show-bin-path",
                                             "--skip-build", "--show-codecov-path",
                                             "--show-code-coverage-path", "--show-coverage-path")):
        return []
    compiler = forwarded["-Xswiftc"]
    feature = "CODERIM_RUST_ACCOUNTING"
    defined = "-D" + feature in compiler or ("-D", feature) in zip(compiler, compiler[1:])
    # Callers building their own bridge can pair the feature with any named archive
    # and corresponding module search path. Swift validates the supplied target ABI.
    has_archive = any(arg.endswith(".a") or arg == "-lcoderim_accounting_bridge"
                      for arg in forwarded["-Xlinker"] + compiler)
    includes = [arg[2:] if arg != "-I" else compiler[i + 1] for i, arg in enumerate(compiler)
                if arg.startswith("-I") and (arg != "-I" or i + 1 < len(compiler))]
    module_supplied = any((Path(path) / "coderim_accounting.h").is_file() for path in includes)
    flags = [] if defined else ["-Xswiftc", "-D" + feature]
    if not module_supplied:
        flags.extend(["-Xswiftc", "-I", "-Xswiftc", str(RUST / "bridge/include")])
    if defined and has_archive:
        return flags
    arches = swift_architectures(options)
    if len(arches) == 1:
        triple = ("aarch64" if arches[0] == "arm64" else arches[0]) + "-apple-darwin"
        archive = pin_link_archive(build_library(triple), scratch / "rust-bridge")
    else:
        with tempfile.TemporaryDirectory(dir=scratch) as staging:
            source = Path(staging) / "universal.a"
            build_universal_library(source, "coderim-accounting-bridge")
            archive = pin_link_archive(source, scratch / "rust-bridge")
    return [*flags, "-Xlinker", str(archive)]


def compare_usage_fixtures(work, archive, parallel=False):
    files = ["TokenUsage", "UsageSnapshot", "CodexTokenObservation", "UsageNormalizer", "RustUsageNormalizer",
             "UsageEvent", "CodexJSONLParser", "RustCodexTokenParser"]
    # Each fixture links a fresh module. Compile its sources together once.
    command = ["swiftc", "-target", f"{platform.machine()}-apple-macosx14.0", "-swift-version", "6",
               "-whole-module-optimization",
               "-O", "-warnings-as-errors", "-Xlinker", "-fatal_warnings", "-package-name", "CodeRim",
               *[str(CORE / (name + ".swift")) for name in files]]
    fixtures = ROOT / "Tests/Fixtures"
    suites = (("swift-contract", "usage-normalization-v1.json"),
              ("parser-contract", "codex-token-parser-v1.json"))

    def compare(case):
        suite, filename = case
        driver = Path(__file__).parent / suite / "main.swift"
        outputs = []
        for name, extra in [("swift", []), ("rust", ["-D", "CODERIM_RUST_ACCOUNTING",
                                                    "-I", str(RUST / "bridge/include"), str(archive)])]:
            binary = work / f"{suite}-{name}"
            subprocess.run([*command, str(driver), *extra, "-o", str(binary)], check=True)
            outputs.append(subprocess.check_output([str(binary), str(fixtures / filename)]))
            binary.unlink()
        if outputs[0] != outputs[1]:
            raise SystemExit(f"{suite}: mismatch between Swift and Rust.")
        print(f"{suite}: {len(json.loads(outputs[0]))} records matched including timestamp bits.")

    run_fixtures(suites, compare, suites if parallel else ())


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
        # The three viewport models spend several minutes on numeric paging.
        # Start them first so their private work overlaps the shorter fixtures.
        independent = (
            "notch-viewport", "pricing-contract", "cost-display", "claude-parser-contract", "line-breaks-contract",
            "quota-window", "threshold-contract", "analytics-calendar", "log-timestamp",
            "copilot-quota", "ollama-quota", "activity-fields", "provider-order", "provider-refresh-order",
            "analytics-chart-contract", "settings-session-rank", "activity-distribution", "app-server-response",
        )
    run_fixtures(suites, compare, independent)

    compare_widgets(work, parallel)


def compare_widgets(work, parallel):
    archive = build_library(package="coderim-widget")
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
        "claude-tail-activity", "claude-monitor-poll", "session-completion", "usage-refresh",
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
    ) if parallel else ()
    run_fixtures(suites, compare, independent)

    subprocess.run(["python3", Path(__file__).parent / "source-read-snapshot/check.py",
                    "--archive", archive, "--arch", platform.machine()], env=environment, check=True)
    subprocess.run(["python3", Path(__file__).parent / "usage-snapshot-read/check.py",
                    "--archive", archive, "--arch", platform.machine()], env=environment, check=True)
    subprocess.run(["python3", Path(__file__).parent / "cli-link-install/check.py",
                    "--archive", archive, "--arch", platform.machine()], env=environment, check=True)
    subprocess.run(["python3", Path(__file__).parent / "claude-tail-activity/compare-projections.py",
                    "--archive", archive, "--arch", platform.machine()], env=environment, check=True)
    subprocess.run(["python3", Path(__file__).parent / "companion-providers/check.py", "--archive", archive], env=environment, check=True)


def compare_hosts(work, suite="all", parallel_usage=False, parallel_storage=False):
    archive = build_library()
    if suite in ("all", "usage"):
        compare_usage(work, archive, parallel_usage)
    if suite in ("all", "storage"):
        compare_storage(work, archive, parallel_storage)


def test_product():
    # The two runtime-generated XCTest suites use the repository's explicit
    # discovery path. Running them by name also covers SwiftPM versions which omit them.
    wrapper = ["python3", ROOT / "Scripts/prepare_swift_dependencies.py"]
    subprocess.run([*wrapper, "--run-swift", "test", "--skip",
                    "ProviderFetchMatrixTests|ProviderAddFlowMatrixTests",
                    "-Xswiftc", "-warnings-as-errors"], cwd=ROOT, check=True)
    product = Path(subprocess.check_output([*wrapper, "--show-bin-path", "-c", "debug"],
                                          cwd=ROOT, text=True).strip().splitlines()[-1])
    bundle = next(path for path in [product / "CodeRimPackageTests.xctest",
                                    product / "CodeRimTests.xctest"] if path.is_dir())
    for suite in ("ProviderFetchMatrixTests", "ProviderAddFlowMatrixTests"):
        subprocess.run(["xcrun", "xctest", "-XCTest", "CodeRimTests." + suite, bundle], check=True)
    subprocess.run(["python3", ROOT / "Tests/Scripts/companion_cli_tests.py", product / "CodeRimCLI"],
                   check=True)


def prepare_bundle_inputs(directory):
    # An explicit archive may be supplied by a caller that already cross-compiled it.
    # Build only the missing inputs. The shell validates them before assembly.
    needed = ("CODERIM_RUST_ACCOUNTING_ARCHIVE", "CODERIM_RUST_WIDGET_ARCHIVE", "CODERIM_MIGRATION_CLI", "CODERIM_CLAUDE_STATUS_BRIDGE")
    if not all(os.environ.get(key) for key in needed) and shutil.which("cargo") is None:
        raise SystemExit("Cargo is required to build the missing Rust package components.")
    for variable, package, name in [
        ("CODERIM_RUST_ACCOUNTING_ARCHIVE", "coderim-accounting-bridge", ARCHIVE),
        ("CODERIM_RUST_WIDGET_ARCHIVE", "coderim-widget", "libcoderim_widget.a"),
    ]:
        if not os.environ.get(variable):
            build_universal_library(directory / name, package)
    for variable, product in (("CODERIM_MIGRATION_CLI", "CodeRimCLI"),
                              ("CODERIM_CLAUDE_STATUS_BRIDGE", "CodeRimClaudeBridge")):
        if not os.environ.get(variable):
            subprocess.run([RUST / "cli/build-macos.sh", directory / product, product], cwd=ROOT, check=True, env={
                **os.environ, "CARGO_TARGET_DIR": str(TARGET), "MACOSX_DEPLOYMENT_TARGET": "14.0",
            })


def replace_bundle(staged, destination):
    # A new destination is a normal same-volume rename. A nonempty bundle requires
    # Darwin's atomic exchange so any concurrent reader sees a complete generation.
    try:
        staged.rename(destination)
        return
    except OSError as error:
        if error.errno not in (errno.ENOTEMPTY, errno.EEXIST):
            raise
    swap = ctypes.CDLL(None, use_errno=True).renamex_np
    swap.argtypes = [ctypes.c_char_p, ctypes.c_char_p, ctypes.c_uint]
    swap.restype = ctypes.c_int
    rename_swap = 0x00000002  # RENAME_SWAP in Darwin's sys/stdio.h.
    if swap(os.fsencode(staged), os.fsencode(destination), rename_swap) != 0:
        number = ctypes.get_errno()
        raise OSError(number, os.strerror(number), destination)


def compare_packaged_helpers(oracle_dir, bundle, work):
    helpers = bundle / "Contents/Helpers"
    reference = work / "reference/CodeRim.app/Contents"
    (reference / "Helpers").mkdir(parents=True)
    shutil.copy2(bundle / "Contents/Info.plist", reference / "Info.plist")
    reference_cli = reference / "Helpers/CodeRimCLI"
    shutil.copy2(oracle_dir / "CodeRimCLI", reference_cli)

    def compare_status_line(arch):
        available = subprocess.run(["/usr/bin/arch", "-" + arch, "/usr/bin/true"], capture_output=True)
        if available.returncode:
            print(f"Claude status-line {arch} was built but cannot execute on this QA host.", flush=True)
            return
        subprocess.run(["python3", ROOT / "Scripts/rust_migration/claude-stdin-bridge/check.py", "--arch", arch,
                        oracle_dir / "CodeRimClaudeBridge", helpers / "CodeRimClaudeBridge"], check=True)

    # Each suite writes to a private fixture. Let the shorter CLI checks start
    # as soon as either architecture finishes checking the status-line helper.
    with ThreadPoolExecutor(max_workers=2) as pool:
        checks = [pool.submit(compare_status_line, arch) for arch in ("x86_64", "arm64")]
        checks.append(pool.submit(subprocess.run, ["python3", RUST / "cli/tests/differential.py",
                                                   reference_cli, helpers / "CodeRimCLI"], cwd=ROOT, check=True))
        checks.append(pool.submit(subprocess.run, ["python3", ROOT / "Tests/Scripts/companion_cli_tests.py",
                                                   helpers / "CodeRimCLI"], check=True))
        for check in checks:
            check.result()


def build_app(work, output):
    # Reserve a new QA destination independently of the normal packaged app path.
    output.mkdir(parents=True, exist_ok=False)
    bundle = output / "CodeRim.app"
    subprocess.run([ROOT / "Scripts/build_release.sh"], cwd=ROOT, check=True, env={
        **os.environ, "CODERIM_APP_PATH": str(bundle), "CODERIM_BUILD_CACHE": str(work),
        "CODERIM_MIGRATION_SYMBOLS_DIR": str(output / "Symbols"),
    })
    # Both helpers derive their version from their enclosing bundle. Give the Swift
    # reference exactly the same Info.plist while running the actual installed Rust helper.
    scratch = Path(os.environ.get("CODERIM_SWIFT_SCRATCH_PATH", ROOT / ".build/coderim-build"))
    oracle_dir = Path(subprocess.check_output([
        "python3", ROOT / "Scripts/prepare_swift_dependencies.py", "--scratch-path", scratch, "--show-bin-path",
        "-c", "release", "--arch", "arm64", "--arch", "x86_64",
    ], cwd=ROOT, text=True).strip().splitlines()[-1])
    for product in ("CodeRimCLI", "CodeRimClaudeBridge"):
        subprocess.run(["python3", ROOT / "Scripts/prepare_swift_dependencies.py", "--scratch-path", scratch, "--run-swift",
                        "build", "-c", "release", "--arch", "arm64", "--arch", "x86_64", "--product", product,
                        "-Xswiftc", "-warnings-as-errors"],
                       cwd=ROOT, check=True)
    compare_packaged_helpers(oracle_dir, bundle, work)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="action", required=True)
    check = sub.add_parser("check")
    check.add_argument("--suite", choices=("all", "usage", "storage"), default="all")
    check.add_argument("--parallel-usage", action="store_true",
                       help="Run at most two isolated usage fixture drivers concurrently")
    check.add_argument("--parallel-storage", action="store_true",
                       help="Run at most two isolated storage fixture drivers concurrently")
    sub.add_parser("test", help="run the Swift package and CLI tests with Rust accounting")
    artifacts = sub.add_parser("prepare-bundle", help="build missing Universal 2 Rust inputs for the package builder")
    artifacts.add_argument("directory", type=Path, help="existing staging directory for the archives and CLI")
    widget = sub.add_parser("widget-archive", help="prepare the universal widget linker input")
    widget.add_argument("cache", type=Path)
    widget.add_argument("source", type=Path, nargs="?")
    replace = sub.add_parser("replace-bundle", help="install the finished bundle at its local build destination")
    replace.add_argument("staged", type=Path)
    replace.add_argument("destination", type=Path)
    app = sub.add_parser("app", help="build the existing universal release bundle with Rust accounting")
    app.add_argument("output", type=Path, help="new directory for the ad-hoc signed app")
    args = parser.parse_args()
    if args.action == "widget-archive":
        with tempfile.TemporaryDirectory() as directory:
            source = args.source
            if source is None:
                source = Path(directory) / "widget.a"
                build_universal_library(source, "coderim-widget")
            archive = pin_link_archive(source, args.cache.absolute())
            for arch in ("arm64", "x86_64"):
                subprocess.run(["lipo", archive, "-verify_arch", arch], check=True)
            print(archive)
        return
    if args.action == "replace-bundle":
        replace_bundle(args.staged, args.destination)
        return
    if args.action == "prepare-bundle":
        prepare_bundle_inputs(args.directory.resolve(strict=True))
        return
    with tempfile.TemporaryDirectory(prefix="coderim-accounting-") as temporary:
        work = Path(temporary)
        if args.action == "check":
            compare_hosts(work, args.suite, args.parallel_usage, args.parallel_storage)
        elif args.action == "test":
            test_product()
        else:
            build_app(work, args.output.resolve())


if __name__ == "__main__":
    main()

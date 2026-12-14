#!/usr/bin/env python3
"""Measure the app process while searching the actual iPhone provider screen in three builds."""
import argparse
import hashlib
from contextlib import ExitStack, contextmanager
import json
import math
from pathlib import Path
import subprocess
import sys

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
PREVIOUS = "e2b2d4ac"
BRIDGE_CONTROL = "68adbbaede03385ca2e2953b671199ee60fbd1cd"
PUBLISHED = "14c332b30fd35cd266b40a4f9384b4b065b63707"


def stage(revision, destination):
    destination.mkdir(parents=True)
    paths = ["iOS", "Sources/CodeRimShared"]
    for path in ["Rust/bridge", "Tests/Fixtures"]:
        if subprocess.run(["git", "cat-file", "-e", f"{revision}:{path}"], cwd=ROOT,
                          stderr=subprocess.DEVNULL).returncode == 0:
            paths.append(path)
    with subprocess.Popen(["git", "archive", revision, *paths], cwd=ROOT,
                          stdout=subprocess.PIPE) as archive:
        subprocess.run(["tar", "-x", "-C", destination], stdin=archive.stdout, check=True)
        if archive.wait() != 0:
            raise RuntimeError(f"Could not export {revision}")

    # The extra XCTest lives only in this temporary test runner. The app and
    # widget are compiled from the selected revision without injecting code.
    source = destination / "iOS/CodeRimMobileUITests/MobileUITests.swift"
    with source.open("a") as target:
        target.write("\n" + (HERE / "SimulatorMeasurement.swift").read_text())


def pinned_manifest(build, label):
    manifests = list((build / "Build/Products").glob("*.xctestrun"))
    if len(manifests) != 1 or not manifests[0].is_file():
        raise ValueError(f"Expected one Xcode test run manifest for {label}")
    return manifests[0]


def check_cached_products(manifest, revision, fresh):
    # Bind the cached manifest and installed bundles to the same source and XCTest.
    products = manifest.parent
    built = products / "Release-iphonesimulator"
    roots = [manifest, built / "CodeRimMobile.app", built / "CodeRimMobileUITests-Runner.app",
             built / "CodeRimLiveActivity.appex"]
    entries = {}
    for root in roots:
        if root.is_symlink() or not (root.is_file() if root == manifest else root.is_dir()):
            raise ValueError(f"Missing or linked iPhone test product: {root.name}")
        for path in sorted(root.rglob("*")) if root.is_dir() else [root]:
            if path.is_symlink():
                if not path.resolve(strict=True).is_relative_to(root.resolve()):
                    raise ValueError(f"Link outside cached iPhone bundle: {path.name}")
                value = {"link": str(path.readlink())}
            elif path.is_file():
                digest = hashlib.sha256()
                with path.open("rb") as product:
                    while chunk := product.read(256 * 1024):
                        digest.update(chunk)
                value = {"sha256": digest.hexdigest(),
                         "execute": path.stat().st_mode & 0o111}
            else:
                continue
            entries[str(path.relative_to(products))] = value
    origin = {"revision": revision, "measurement": hashlib.sha256((HERE / "SimulatorMeasurement.swift").read_bytes()).hexdigest(),
              "files": entries}
    receipt = products / "coderim-test-origin.json"
    if receipt.is_symlink() or (receipt.exists() and not receipt.is_file()):
        raise ValueError("Linked or irregular iPhone cache origin")
    if fresh:
        receipt.write_text(json.dumps(origin, sort_keys=True))
    elif not receipt.is_file() or json.loads(receipt.read_bytes()) != origin:
        raise ValueError(f"Cached iPhone test products differ from their build record for {revision}")


class ProviderJourneyFailed(ValueError):
    """The requested simulator finished a known XCTest case with a failure."""


def record_results(result, directory, run, device):
    def export(kind):
        payload = subprocess.check_output(
            ["xcrun", "xcresulttool", "get", "test-results", kind, "--path", result]
        )
        (directory / (run + "-" + kind + ".json")).write_bytes(payload)
        return json.loads(payload)

    tests = export("tests")
    nodes = list(tests["testNodes"])
    performance = export("metrics")
    if [target.get("deviceId") for target in tests.get("devices", [])] != [device]:
        raise ValueError(f"Expected provider UI journeys on the single requested simulator {device}")

    suite_url = "test://com.apple.xcode/CodeRimMobile/CodeRimMobileUITests/"
    cases = {}
    while nodes:
        node = nodes.pop()
        nodes.extend(node.get("children", []))
        if node["nodeType"] == "Test Case":
            cases.setdefault(node["nodeIdentifier"], []).append((node.get("nodeIdentifierURL"), node.get("result")))
    search = "ProviderSearchMeasurement/testSearch()"
    traits = "ProviderSearchMeasurement/testSelectionTraits()"
    if set(cases) != {search, traits}:
        raise ValueError(f"Missing or unexpected provider UI cases: {sorted(cases)}")
    if not isinstance(performance, list):
        raise ValueError("Expected an array of provider performance results")
    failed = []
    for case in (search, traits):
        expected_url = suite_url + case.removesuffix("()")
        if cases.get(case) == [(expected_url, "Failed")]:
            failed.append(case)
        elif cases.get(case) != [(expected_url, "Passed")]:
            raise ValueError(f"Missing or unexpected provider UI journey: {case}: {cases.get(case)}")
    if search in failed and not performance:
        raise ProviderJourneyFailed(", ".join(failed))

    device_runs = [
        sample for case in performance
        if case["testIdentifier"] == search and case.get("testIdentifierURL") == suite_url + search.removesuffix("()")
        for sample in case["testRuns"] if sample["device"]["deviceId"] == device
    ]
    if len(device_runs) != 1:
        raise ValueError(f"Expected one provider search measurement run on {device}, found {len(device_runs)}")
    for name in ["com.apple.dt.XCTMetric_CPU-dev.coderim.mobile.time", "com.apple.dt.XCTMetric_Clock.time.monotonic"]:
        series = [metric for metric in device_runs[0]["metrics"] if metric["identifier"] == name]
        if len(series) != 1 or series[0].get("unitOfMeasurement") != "s":
            raise ValueError(f"Expected one {name} series in seconds on {device}")
        values = series[0]["measurements"]
        if len(values) != 7 or not all(type(v) in (int, float) and math.isfinite(v) and v > 0 for v in values):
            raise ValueError(f"Missing seven measured provider searches for {name} on {device}")
    if failed:
        raise ProviderJourneyFailed(", ".join(failed))


@contextmanager
def fixed_clock(device):
    command = ["xcrun", "simctl", "status_bar", device]
    try:
        subprocess.run([*command, "override", "--time", "9:41"], check=True)
        yield
    except BaseException:
        # Report cleanup trouble without replacing the build, test or interrupt that caused it.
        try:
            subprocess.run([*command, "clear"], check=True)
        except (OSError, subprocess.CalledProcessError) as error:
            print(f"Could not clear simulator status bar: {error}", file=sys.stderr)
        raise
    else:
        subprocess.run([*command, "clear"], check=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--device", required=True, help="Available iPhone Simulator UDID")
    parser.add_argument("--out", type=Path, required=True, help="New directory for source and results")
    parser.add_argument("--candidate", default="HEAD")
    parser.add_argument("--previous", help="Override the previous implementation (optimized runs use the pinned Rust search bridge)")
    parser.add_argument("--optimized", action="store_true",
                        help="Measure Release code with the synthetic debug fixture, in reversed pairs")
    parser.add_argument("--first", choices=("previous", "candidate"),
                        help="Build that occupies the first and last optimized measurements (default: candidate)")
    parser.add_argument("--reuse-reference-build", action="store_true",
                        help="Keep the pinned Release reference's derived data beside the new results directory")
    parser.add_argument("--reuse-published-build", action="store_true",
                        help="Include the v2.1.41 build in the pinned reference cache")
    parser.add_argument("--restored-reference-products", action="store_true",
                        help="Run pinned references from an exact CI cache hit containing their Xcode test products")
    parser.add_argument("--include-published", action="store_true",
                        help="Run the published provider screen after the four optimized measurements on the same device")
    parser.add_argument("--wait-for-boot", action="store_true",
                        help="Build while the hosted simulator starts, then wait for boot and fix its status-bar clock")
    parser.add_argument("--cache-ready-output", type=Path,
                        help="Append a CI output after both freshly built pinned references pass and retain their integrity")
    args = parser.parse_args()
    if args.cache_ready_output and not args.reuse_published_build:
        parser.error("--cache-ready-output requires --reuse-published-build")
    if args.include_published and not args.optimized:
        parser.error("--include-published requires --optimized")
    if args.first and not args.optimized:
        parser.error("--first requires --optimized")
    if args.wait_for_boot and not args.optimized:
        parser.error("--wait-for-boot requires --optimized")
    if args.reuse_reference_build and (not args.optimized or args.previous):
        parser.error("--reuse-reference-build requires the pinned optimized reference")
    if args.restored_reference_products and not args.reuse_reference_build:
        parser.error("--restored-reference-products requires --reuse-reference-build")
    if args.reuse_published_build and not (args.include_published and args.reuse_reference_build):
        parser.error("--reuse-published-build requires --include-published and --reuse-reference-build")
    out = args.out.resolve()
    out.mkdir(parents=True, exist_ok=False)
    previous = args.previous or (BRIDGE_CONTROL if args.optimized else PREVIOUS)
    builds = {"previous": previous, "candidate": args.candidate, "published": "v2.1.41"}
    order = list(builds)
    if args.optimized:
        first = args.first or "candidate"
        second = "candidate" if first == "previous" else "previous"
        order = [first, second, second, first]
        if args.include_published:
            order.append("published")
    print("Provider comparison order:", " / ".join(order), flush=True)
    revisions = {label: subprocess.check_output(
        ["git", "rev-parse", "--verify", builds[label] + "^{commit}"], cwd=ROOT, text=True
    ).strip() for label in dict.fromkeys(order)}
    (out / "source-revisions.json").write_text(json.dumps(revisions, indent=2) + "\n")
    with ExitStack() as cleanup:
        measure_builds(args, out, order, revisions, cleanup, args.cache_ready_output)


def measure_builds(args, out, order, revisions, cleanup, cache_ready_output=None):
    completed_builds = set()
    failed_visits = []
    passed_references = {}
    dashboard_build = out / "dashboard-candidate-build"
    suite = ["-parallel-testing-enabled", "NO", "-only-testing:CodeRimMobileUITests/ProviderSearchMeasurement"]
    test_destination = "platform=iOS Simulator,id=" + args.device
    if args.optimized:
        test_destination += ",arch=arm64"

    def project_options(build):
        options = ["-project", "iOS/CodeRimMobile.xcodeproj", "-scheme", "CodeRimMobile",
                   "-derivedDataPath", build]
        if args.optimized:
            # DEBUG supplies the existing synthetic relay; the optimized target and
            # the application code under measurement otherwise use Release settings.
            options.extend(["-configuration", "Release", "SWIFT_ACTIVE_COMPILATION_CONDITIONS=$(inherited) DEBUG",
                            "ENABLE_TESTABILITY=YES", "ARCHS=arm64", "ONLY_ACTIVE_ARCH=YES",
                            # Earlier projects copy signed XCTest support and the signed extension.
                            "COPY_PHASE_STRIP=NO"])
        return options

    def compile_tests(name, destination, options):
        # build-for-testing writes the .xctestrun used on cold and restored reference visits.
        compile_dir = out / "compile"
        compile_dir.mkdir(exist_ok=True)
        with (out / (name + "-build.log")).open("w") as log:
            # The optimized build already specifies arm64 and can compile while the device boots.
            subprocess.run(["xcodebuild", "build-for-testing", *options,
                            "-destination", "generic/platform=iOS Simulator", *suite, "-resultBundlePath",
                            compile_dir / (name + ".xcresult")], cwd=destination, stdout=log,
                           stderr=subprocess.STDOUT, check=True)

    for index, label in enumerate(order, 1):
        if label == "candidate" and args.optimized:
            dashboard_build.unlink(missing_ok=True)
        if label == "published" and args.reuse_published_build and revisions[label] != PUBLISHED:
            raise ValueError("Expected the published v2.1.41 source revision")
        destination = out / label
        if not destination.exists():
            stage(revisions[label], destination)
        run = f"{index}-{label}"
        result = out / (run + ".xcresult")
        action = "test-without-building" if label in completed_builds else "test"
        build = out / (label + "-build")
        pinned_reference = ((label == "previous" and args.reuse_reference_build)
                            or (label == "published" and args.reuse_published_build))
        if pinned_reference:
            # Keep the two manifests separate. Build v2.1.41 only after the original four runs.
            suffix = "published" if label == "published" else "reference"
            build = out.with_name(f"{out.name}-{suffix}-build")
        options = project_options(build)
        booting = index == 1 and args.wait_for_boot
        if pinned_reference:
            build_first = not args.restored_reference_products and label not in completed_builds
        else:
            build_first = booting
        if build_first:
            compile_tests("first" if index == 1 else suffix, destination, options)
            action = "test-without-building"
        elif booting and pinned_reference and label == "previous" and "candidate" in order:
            # A restored control needs no compilation. Use the same generic arm64
            # build as candidate-first runs while the Simulator is still starting.
            candidate = out / "candidate"
            if not candidate.exists():
                stage(revisions["candidate"], candidate)
            compile_tests("candidate", candidate, project_options(out / "candidate-build"))
            completed_builds.add("candidate")
        if booting:
            subprocess.run(["xcrun", "simctl", "bootstatus", args.device, "-b"], check=True)
            cleanup.enter_context(fixed_clock(args.device))
        if pinned_reference:
            manifest = pinned_manifest(build, label)
            # A restored previous build needs the same checks even when it is the only pinned app.
            check_cached_products(manifest, revisions[label], build_first)
            action = "test-without-building"
            options = ["-xctestrun", manifest]
        command = ["xcodebuild", action, *options, "-destination", test_destination, *suite, "-resultBundlePath", result]
        with (out / (run + ".log")).open("w") as log:
            process = subprocess.run(command, cwd=destination, stdout=log, stderr=subprocess.STDOUT)
        if process.returncode:
            print(f"{run}: xcodebuild exited with {process.returncode}, see {run}.log", file=sys.stderr)
            if not (result / "Info.plist").is_file():
                process.check_returncode()
        try:
            record_results(result, out, run, args.device)
        except ProviderJourneyFailed as error:
            if process.returncode not in (0, 65):
                process.check_returncode()
            failure = f"{run}: {error}"
            print(failure, file=sys.stderr, flush=True)
            failed_visits.append(failure)
        else:
            process.check_returncode()
            if pinned_reference:
                passed_references[label] = build
            if args.optimized and label == "candidate":
                # A later control can fail after the dashboard XCTest product is already usable.
                dashboard_build.write_text(f"{revisions[label]} {args.device}\n")
        completed_builds.add(label)

    # A recorded UI failure stays red even if the same pinned binary also passed.
    # Publish only a complete cold pair whose bytes still match each build receipt.
    if (cache_ready_output and not args.restored_reference_products
            and passed_references.keys() == {"previous", "published"}):
        for label, build in passed_references.items():
            check_cached_products(pinned_manifest(build, label), revisions[label], fresh=False)
        with cache_ready_output.open("a") as output:
            output.write("reference-products-ready=true\n")

    if failed_visits:
        raise ProviderJourneyFailed("Failed provider UI journeys: " + "; ".join(failed_visits))


if __name__ == "__main__":
    main()

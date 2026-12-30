#!/usr/bin/env python3
"""Build the preview iPhone app and extension, using only a private simulator."""
import argparse
from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager
import json
import os
from pathlib import Path
import platform
import plistlib
import re
import subprocess
import sys
import tempfile

sys.dont_write_bytecode = True
from xcode_project import Project
from macos import ROOT, RUST, APPLE, BUILD, INCLUDE, metadata, version_info, validate, run, read
from mac_resources import notices
from phone_signing import IDENTITY as ID, DevelopmentPush, validate_relay

APP = "CodeRimPhone"
EXT = "CodeRimLive"
MINIMUM = "17.2"
SIM_ARCH = "x86_64" if platform.machine() == "x86_64" else "arm64"
TARGETS = {"iphoneos": "aarch64-apple-ios",
           "iphonesimulator": "x86_64-apple-ios" if SIM_ARCH == "x86_64" else "aarch64-apple-ios-sim"}


def compile_rust(simulator_only=False):
    args = ["cargo", "build", "-p", "coderim-apple-bridge", "--release", "--locked"]
    targets = [TARGETS["iphonesimulator"]] if simulator_only else TARGETS.values()
    for target in targets:
        args += ["--target", target]
    run(*args, cwd=RUST, env={**os.environ, "IPHONEOS_DEPLOYMENT_TARGET": MINIMUM})


def licenses(root):
    output = root / "ThirdPartyLicenses.json"
    if not output.exists():
        sources = notices("iOS")
        output.write_text(json.dumps({"codeRim": (ROOT / "LICENSE").read_text(), "dependencies": sources}))
    return output


def plist(work, version, number, extension=False):
    info = {
        "CFBundleDevelopmentRegion": "en", "CFBundleLocalizations": ["en", "ko"],
        "CFBundleDisplayName": "CodeRim Preview", "CFBundleIdentifier": "$(PRODUCT_BUNDLE_IDENTIFIER)",
        "CFBundleName": "$(PRODUCT_NAME)", "CFBundleExecutable": "$(EXECUTABLE_NAME)",
        "CFBundlePackageType": "XPC!" if extension else "APPL",
        "CFBundleShortVersionString": version, "CFBundleVersion": number,
        "CFBundleInfoDictionaryVersion": "6.0", "NSSupportsLiveActivities": True,
    }
    if extension:
        info["NSExtension"] = {"NSExtensionPointIdentifier": "com.apple.widgetkit-extension"}
    else:
        info.update({
            "LSRequiresIPhoneOS": True, "UILaunchScreen": {},
            "UIApplicationSceneManifest": {"UIApplicationSupportsMultipleScenes": False},
            "UISupportedInterfaceOrientations": ["UIInterfaceOrientationPortrait"],
            "NSCameraUsageDescription": "Scan the pairing code on your computer to connect it to this iPhone.",
            "CFBundleURLTypes": [{"CFBundleURLName": ID, "CFBundleURLSchemes": ["coderim-preview"]}],
        })
    path = work / ("Live.plist" if extension else "Phone.plist")
    path.write_bytes(plistlib.dumps(info))
    return str(path)


def generate(work, simulator, signing=None):
    validate(not (simulator and signing), "Development profiles require a device build")
    data = metadata()
    _, version, number = version_info(data)
    project = Project(work, APP, {
        "SDKROOT": "iphoneos", "SUPPORTED_PLATFORMS": "iphoneos iphonesimulator",
        "TARGETED_DEVICE_FAMILY": "1", "IPHONEOS_DEPLOYMENT_TARGET": MINIMUM,
        "SWIFT_VERSION": "6.0", "SWIFT_STRICT_CONCURRENCY": "complete",
        "SWIFT_TREAT_WARNINGS_AS_ERRORS": "YES", "ALWAYS_SEARCH_USER_PATHS": "NO",
        "SWIFT_INCLUDE_PATHS": [f'"{INCLUDE}"'], "ENABLE_DEBUG_DYLIB": "NO",
        "COPY_PHASE_STRIP": "NO",
        "CODE_SIGN_STYLE": "Manual", "DEVELOPMENT_TEAM": "",
        "CODE_SIGNING_ALLOWED[sdk=iphoneos*]": "NO", "CODE_SIGN_IDENTITY[sdk=iphonesimulator*]": "-",
        "ENABLE_USER_SCRIPT_SANDBOXING": "YES", "CLANG_ENABLE_MODULES": "YES",
    })
    libraries = {}
    sdk = "iphonesimulator" if simulator else "iphoneos"
    target = TARGETS[sdk]
    lib = Path(data["target_directory"]) / target / "release/libcoderim_apple_bridge.a"
    validate(lib.is_file(), f"Missing Rust library for {target}")
    libraries[f"OTHER_LDFLAGS[sdk={sdk}*]"] = [f'"{lib}"']
    shared = [APPLE / "Shared/Bridge.swift", *sorted((APPLE / "PhoneShared").glob("*.swift"))]
    fixture = [RUST / "crates/mobile/fixtures/phone.json"] if simulator else []
    if simulator:
        shared.append(APPLE / "Tests/Fixture.swift")
    translations = APPLE / "PhoneShared/ko.lproj/Localizable.strings"
    extension = project.target(EXT, "extension", {
        **libraries, **(signing.options(work, extension=True) if signing else {}),
        "APPLICATION_EXTENSION_API_ONLY": "YES",
        "INFOPLIST_FILE": plist(work, version, number, True),
        "PRODUCT_BUNDLE_IDENTIFIER": ID + ".live", "SKIP_INSTALL": "YES",
    }, [*shared, *sorted((APPLE / "Live").glob("*.swift"))], [translations])
    originals = ROOT / "iOS/CodeRimMobile"
    app = project.target(APP, "app", {
        **libraries, **(signing.options(work, extension=False) if signing else {}),
        "ASSETCATALOG_COMPILER_APPICON_NAME": "AppIcon",
        "INFOPLIST_FILE": plist(work, version, number), "PRODUCT_BUNDLE_IDENTIFIER": ID,
    }, [*shared, *sorted((APPLE / "Phone").glob("*.swift"))],
        [originals / "Assets.xcassets", originals / "PrivacyInfo.xcprivacy", translations,
         translations.with_name("InfoPlist.strings"), licenses(work.parent), *fixture], embeds=[extension])
    tests = []
    if simulator:
        tests.append(project.target("PhoneTests", "unit", {
            "GENERATE_INFOPLIST_FILE": "YES", "PRODUCT_BUNDLE_IDENTIFIER": ID + ".tests",
            "BUNDLE_LOADER": "$(TEST_HOST)", "TEST_HOST": f"$(BUILT_PRODUCTS_DIR)/{APP}.app/{APP}",
        }, [APPLE / "Tests/PhoneUnitTests.swift"], depends=[app]))
        tests.append(project.target("PhoneUITests", "ui", {
            "GENERATE_INFOPLIST_FILE": "YES", "PRODUCT_BUNDLE_IDENTIFIER": ID + ".uitests",
            "TEST_TARGET_NAME": APP, "IPHONEOS_DEPLOYMENT_TARGET": "18.0",
        }, [APPLE / "Tests/PhoneUITests.swift"], depends=[app]))
    project.save(app, tests)
    return project.path


def build(root, simulator, signing=None):
    work = root / ("simulator" if simulator else "device")
    work.mkdir(parents=True, exist_ok=True)
    project = generate(work, simulator, signing)
    config = "Debug" if simulator else "Release"
    platform = "iOS Simulator" if simulator else "iOS"
    sdk = "iphonesimulator" if simulator else "iphoneos"
    derived = work / "DerivedData"
    # Keep XCTest output, including the failed assertion and its source line.
    # The simulator's xcresult is local to the disposable runner.
    xcode = ["xcodebuild", "-project", project, "-scheme", APP,
             "-configuration", config, "-derivedDataPath", derived]
    action = "build-for-testing" if simulator else "build"
    arch = SIM_ARCH if simulator else "arm64"
    run(*xcode, "-quiet", "-destination", "generic/platform=" + platform,
        "ARCHS=" + arch, "ONLY_ACTIVE_ARCH=NO", action)
    app = derived / f"Build/Products/{config}-{sdk}/{APP}.app"
    live = app / f"PlugIns/{EXT}.appex"
    for bundle, name, identity in ((app, APP, ID), (live, EXT, ID + ".live")):
        info = plistlib.loads((bundle / "Info.plist").read_bytes())
        validate(info["CFBundleIdentifier"] == identity, "Unexpected product identity")
        if signing:
            signing.verify(bundle, extension=identity != ID)
        validate((bundle / "ko.lproj/Localizable.strings").is_file(), "Missing Korean resources")
        validate(read("xcrun", "lipo", "-archs", bundle / name) == arch, "Unexpected architecture")
        validate((bundle / "Metadata.appintents").is_dir(), "Missing LiveActivityIntent metadata")
    validate((app / "phone.json").exists() == simulator, "Simulator fixture leaked into device product")
    validate((app / "PrivacyInfo.xcprivacy").is_file(), "Missing privacy manifest")
    validate(json.loads((app / "ThirdPartyLicenses.json").read_bytes())["dependencies"], "Missing notices")
    print(f"{sdk} app and extension verified at {app}", flush=True)
    return xcode


@contextmanager
def booted_simulator(root):
    runtimes = json.loads(read("xcrun", "simctl", "list", "runtimes", "--json"))["runtimes"]
    available = [r for r in runtimes if r["name"].startswith("iOS") and r["isAvailable"]]
    validate(available, "Install an iOS Simulator runtime to execute iOS tests")
    runtime = max(available, key=lambda r: tuple(map(int, r["version"].split("."))))
    hardware = "com.apple.CoreSimulator.SimDeviceType.iPhone-17-Pro"
    # A cold hosted runner can spend several minutes migrating simulator data.
    # Retry only setup. Once XCTest starts, its result is final.
    for attempt in (1, 2):
        name = f"CodeRim-Preview-{root.name}-{attempt}"
        uid = read("xcrun", "simctl", "create", name, hardware, runtime["identifier"])
        print(f"Booting a fresh iPhone 17 Pro on {runtime['name']} (attempt {attempt}/2)", flush=True)
        try:
            log = root / f"boot-{attempt}.log"
            try:
                with log.open("w") as output:
                    run("xcrun", "simctl", "bootstatus", uid, "-b", stdout=output,
                        stderr=subprocess.STDOUT, timeout=480)
            except (subprocess.TimeoutExpired, subprocess.CalledProcessError) as error:
                print(f"Simulator boot failed: {error}\n{log.read_text(errors='replace')[-1200:]}",
                      file=sys.stderr, flush=True)
                if attempt == 2:
                    raise
                continue
            yield uid
            return
        finally:
            try:
                subprocess.run(["xcrun", "simctl", "shutdown", uid], check=False, timeout=60)
            except subprocess.TimeoutExpired:
                print("Simulator shutdown timed out, requesting deletion", file=sys.stderr)
            run("xcrun", "simctl", "delete", uid, timeout=60)


def test(root, prepare, only):
    # The generic Xcode destination never needs a booted device. Start it
    # while the private simulator boots and join both before running XCTest.
    with ThreadPoolExecutor(max_workers=1) as worker:
        product = worker.submit(prepare)
        with booted_simulator(root) as uid:
            run_suites(root, product.result(), only, uid)


def run_suites(root, xcode, only, uid):
    try:
        for group in only or ["PhoneTests", "PhoneUITests"]:
            result = root / (group.replace("/", "-") + ".xcresult")
            run(*xcode, "-destination", "id=" + uid, "-parallel-testing-enabled", "NO",
                "-only-testing:" + group, "-resultBundlePath", result, "test-without-building", timeout=650)
            summary = json.loads(read("xcrun", "xcresulttool", "get", "test-results", "summary", "--path", result))
            validate(summary["result"] == "Passed"
                     and summary["passedTests"] == summary["totalTestCount"] > 0
                     and summary["skippedTests"] == 0 and summary["failedTests"] == 0,
                     f"Incomplete {group}")
            if group in ("PhoneTests", "PhoneUITests"):
                source = "PhoneUnitTests.swift" if group == "PhoneTests" else "PhoneUITests.swift"
                expected = re.findall(r"^\s*func test\w+\(", (APPLE / "Tests" / source).read_text(), re.M)
                validate(len(expected) == summary["totalTestCount"], f"Discovery mismatch in {group}")
            print(f"{group} passed {summary['passedTests']} tests. Evidence at {result}", flush=True)
    except Exception:
        # Capture only the preview extension's diagnostics on this disposable
        # simulator. SpringBoard may reject a widget before app assertions run.
        with (root / "live.log").open("w") as log:
            predicate = ('process == "CodeRimLive" OR (eventMessage CONTAINS[c] "coderim" AND '
                         '(subsystem CONTAINS[c] "activity" OR process == "chronod" OR '
                         'process == "SpringBoard" OR process == "WidgetRenderer-Activities"))')
            subprocess.run(["xcrun", "simctl", "spawn", uid, "log", "show", "--last", "8m",
                            "--style", "compact", "--predicate", predicate], check=False, stdout=log,
                           timeout=60)
        raise


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--simulator-only", action="store_true")
    parser.add_argument("--build-only", action="store_true")
    parser.add_argument("--only-testing", action="append")
    parser.add_argument("--development-push", nargs=3, metavar=("TEAM", "APP_PROFILE_UUID", "LIVE_PROFILE_UUID"),
                        help="Use installed Apple Development profiles for sandbox APNs on a test device")
    args = parser.parse_args()
    validate_relay(RUST / "apps/relay/wrangler.toml")
    if args.development_push and args.simulator_only:
        parser.error("Development push requires a device build")
    signing = DevelopmentPush(*args.development_push) if args.development_push else None
    BUILD.mkdir(parents=True, exist_ok=True)
    work = Path(tempfile.mkdtemp(prefix="ios-preview-", dir=BUILD))
    print(f"iOS build directory {work}", flush=True)

    def prepare():
        compile_rust(args.simulator_only)
        if not args.simulator_only:
            build(work, False, signing)
        return build(work, True)

    if args.build_only:
        prepare()
    else:
        test(work, prepare, args.only_testing)


if __name__ == "__main__":
    main()

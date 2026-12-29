#!/usr/bin/env python3
"""Build the local macOS universal preview with a separate identity and store."""
from pathlib import Path
import argparse
import json
import os
import platform
import plistlib
import shutil
import subprocess
import sys
import tempfile
import zipfile

sys.dont_write_bytecode = True
from widget_sources import app_enum, ROOT, CATALOG
from xcode_project import Project
from Tests.widget_fixture import build_fixture
from mac_resources import FRAMEWORK_SHA, sparkle, stage_resources, test_archive_signature
from mac_distribution import build_manifest, digest, distribution, minimal_environment
from mac_updates import service_smoke
from mac_channel import channel, settings as update_settings
from cli_link import change

RUST = ROOT / "rust"
APPLE = RUST / "apple"
INCLUDE = RUST / "platform/apple-bridge/include"
BUILD = ROOT / ".build/rust-rewrite"
APP = "CodeRim Preview"
WIDGET = "CodeRimWidget"
IDENTITY = "dev.coderim.CodeRim.RustPreview"
ARCHES = {"arm64": "aarch64-apple-darwin", "x86_64": "x86_64-apple-darwin"}
PACKAGES = ["coderim-desktop", "coderim-cli", "coderim-claude-bridge", "coderim-apple-bridge"]
LAUNCHERS = {"LaunchCodex.command": "codex", "LaunchClaude.command": "claude"}


def run(*args, **kwargs):
    return subprocess.run([str(arg) for arg in args], check=True, **kwargs)


def read(*args, **kwargs):
    return run(*args, capture_output=True, text=True, **kwargs).stdout.strip()


def validate(ok, message):
    if not ok:
        raise RuntimeError(message)


def metadata():
    return json.loads(read("cargo", "metadata", "--locked", "--format-version", 1, "--no-deps", cwd=RUST))


def version_fields(version):
    # Sparkle compares CFBundleVersion. Each preview must have its own build
    # number even if CFBundleShortVersionString has not changed.
    numerals, _, tag = version.partition("-")
    revision = tag[5:] if tag.startswith("rust.") else "1"
    validate(revision.isascii() and revision.isdecimal(), "Invalid preview revision")
    major, minor, patch = map(int, numerals.split("."))
    return numerals, f"{major * 10000 + minor * 100 + patch}.{revision}"


def version_info(data):
    version = next(p["version"] for p in data["packages"] if p["name"] == "coderim-desktop")
    return version, *version_fields(version)


def ensure_universal(path):
    actual = set(read("xcrun", "lipo", "-archs", path).split())
    validate(actual == set(ARCHES), f"Unexpected architectures in {path.name}: {actual}")


def check_runtime(path):
    # Both slices of each product binary must load on the declared minimum OS.
    # Sparkle is upstream code with its own, lower deployment target.
    if path.name != "Sparkle":
        versions = [line.split()[1] for line in read("xcrun", "vtool", "-show-build", path).splitlines()
                    if line.strip().startswith("minos ")]
        validate(versions == ["14.0"] * len(ARCHES), f"Incorrect deployment target for {path.name}")
    for arch in ARCHES:
        dependencies = read("xcrun", "otool", "-arch", arch, "-L", path)
        links = [line.strip().split(" (compatibility version", 1)[0]
                 for line in dependencies.splitlines() if line.startswith("\t")]
        validate(links and all(link.startswith(("/System/Library/", "/usr/lib/", "@rpath/",
                                               "@loader_path/", "@executable_path/")) for link in links),
                 f"Non-portable library reference in {path.name} ({arch})")


def universal(output, parts):
    output.parent.mkdir(parents=True, exist_ok=True)
    run("xcrun", "lipo", "-create", *parts, "-output", output)
    ensure_universal(output)


def cargo_build(packages):
    args = ["cargo", "build", "--locked", "--release"]
    for target in ARCHES.values():
        args += ["--target", target]
    for package in packages:
        args += ["-p", package]
    run(*args, cwd=RUST, env={**os.environ, "MACOSX_DEPLOYMENT_TARGET": "14.0"})


def widget(work, library, version, number):
    sources = [APPLE / "Shared/Bridge.swift", *sorted((APPLE / "Widgets").glob("*.swift")),
               app_enum(work / "ProviderID.swift")]
    info = {
        "CFBundleIdentifier": "$(PRODUCT_BUNDLE_IDENTIFIER)",
        "CFBundleName": WIDGET,
        "CFBundleDisplayName": APP,
        "CFBundlePackageType": "XPC!",
        "CFBundleVersion": number,
        "CFBundleExecutable": WIDGET,
        "CFBundleShortVersionString": version,
        "CFBundleDevelopmentRegion": "en",
        "CFBundleInfoDictionaryVersion": "6.0",
        "LSMinimumSystemVersion": "14.0",
        "NSExtension": {"NSExtensionPointIdentifier": "com.apple.widgetkit-extension"},
    }
    plist = work / "Widget.plist"
    plist.write_bytes(plistlib.dumps(info))
    project = Project(work, WIDGET, {"SDKROOT": "macosx", "MACOSX_DEPLOYMENT_TARGET": "14.0"})
    main = project.target(WIDGET, "extension", {
        "APPLICATION_EXTENSION_API_ONLY": "YES",
        "ALWAYS_SEARCH_USER_PATHS": "NO",
        "CODE_SIGNING_ALLOWED": "NO",
        "ENABLE_APP_SANDBOX": "YES",
        "ENABLE_DEBUG_DYLIB": "NO",
        "GENERATE_INFOPLIST_FILE": "NO",
        "INFOPLIST_FILE": str(plist),
        "PRODUCT_BUNDLE_IDENTIFIER": IDENTITY + ".widget",
        "SKIP_INSTALL": "YES",
        "SWIFT_VERSION": "6.0",
        "SWIFT_TREAT_WARNINGS_AS_ERRORS": "YES",
        "SWIFT_INCLUDE_PATHS": [f'"{INCLUDE}"'],
        "OTHER_LDFLAGS": [f'"{library}"'],
    }, sources)
    project.save(main)
    derived = work / "DerivedData"
    run("xcodebuild", "-quiet", "-project", project.path, "-scheme", WIDGET,
        "-configuration", "Release", "-destination", "generic/platform=macOS",
        "-derivedDataPath", derived, "ARCHS=arm64 x86_64", "ONLY_ACTIVE_ARCH=NO", "build")
    built = derived / f"Build/Products/Release/{WIDGET}.appex"
    ensure_universal(built / "Contents/MacOS" / WIDGET)
    metadata_path = built / "Contents/Resources/Metadata.appintents"
    validate(metadata_path.is_dir() and any(metadata_path.iterdir()), "No AppIntents metadata")
    data = json.loads((metadata_path / "extract.actionsdata").read_bytes())
    expected = {
        "CodeRimWidget.UsageWidgetConfiguration": ["provider"],
        "CodeRimWidget.MetricWidgetConfiguration": ["provider", "metric"],
    }
    actual = {v["fullyQualifiedTypeName"]: [p["name"] for p in v["parameters"]]
              for v in data["actions"].values()}
    validate(expected == actual, "Changed saved widget configuration identifiers")
    enums = {v["identifier"]: [p["identifier"] for p in v["cases"]] for v in data["enums"]}
    validate(enums.get("CompanionProviderID") == [p["id"] for p in json.loads(CATALOG.read_bytes())],
             "Changed saved widget provider identifiers")
    validate(enums.get("CompanionWidgetMetric") ==
             ["automatic", "todayTokens", "todayCost", "monthCost", "credits"],
             "Changed saved widget metric identifiers")
    return built, sources


def render_test(work, library, sources):
    test = work / "WidgetSmoke"
    target = platform.machine() + "-apple-macosx14.0"
    run("xcrun", "--sdk", "macosx", "swiftc", "-D", "WIDGET_SMOKE", "-O",
        "-target", target, "-parse-as-library", "-swift-version", "6", "-warnings-as-errors",
        "-I", INCLUDE, *sources, APPLE / "Tests/WidgetSmoke.swift", library, "-o", test)
    fixture = work / "widget.json"
    build_fixture(fixture)
    run(test, fixture, work / "screens", timeout=60)
    validate(len(list((work / "screens").glob("*.png"))) == 25, "Not all widget samples were rendered")


def build(work, widgets_only, test_homebrew=False, updates=None):
    data = metadata()
    version, marketing, number = version_info(data)
    cargo_build(["coderim-apple-bridge"] if widgets_only else PACKAGES)
    outputs = [Path(data["target_directory"]) / target / "release" for target in ARCHES.values()]
    library = work / "libcoderim_apple_bridge.a"
    universal(library, [directory / library.name for directory in outputs])
    extension, sources = widget(work, library, marketing, number)
    render_test(work, library, sources)
    if widgets_only:
        print("PASS Universal WidgetKit extension", extension)
        return
    package(work, outputs, extension, version, marketing, number, test_homebrew, updates)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--widgets-only", action="store_true")
    parser.add_argument("--test-homebrew", action="store_true",
                        help="Install and remove the Cask in a separate temporary Homebrew prefix")
    parser.add_argument("--preview-feed", help="Separate HTTPS /preview/ appcast URL")
    parser.add_argument("--public-key", help="Sparkle public EdDSA key for the preview channel")
    modes = parser.add_mutually_exclusive_group()
    modes.add_argument("--update-mode", choices=("automatic", "notify", "manual", "off"),
                       help="Automatic download and install on quit (default), notify, manual, or offline")
    modes.add_argument("--auto-checks", action="store_const", const="notify", dest="update_mode",
                       help="Check on a schedule and ask before downloading")
    args = parser.parse_args()
    if args.widgets_only and (args.test_homebrew or args.preview_feed or args.public_key or args.update_mode):
        parser.error("Homebrew and update checks require the full app")
    try:
        updates = channel(args.update_mode or "automatic", args.preview_feed, args.public_key)
    except ValueError as error:
        parser.error(str(error))
    BUILD.mkdir(parents=True, exist_ok=True)
    work = Path(tempfile.mkdtemp(prefix="mac-preview-", dir=BUILD))
    print("Building in", work, flush=True)
    build(work, args.widgets_only, args.test_homebrew, updates)



def host_services(work, frameworks, framework):
    name = "libCodeRimHostServices.dylib"
    binaries = []
    for arch in ARCHES:
        output = work / f"{arch}-{name}"
        run("xcrun", "--sdk", "macosx", "swiftc", "-emit-library", "-parse-as-library",
            "-target", arch + "-apple-macosx14.0", "-swift-version", "6", "-warnings-as-errors",
            "-O", "-module-name", "CodeRimHostServices", "-Xlinker", "-install_name", "-Xlinker",
            "@rpath/" + name, "-F", framework.parent, "-framework", "Sparkle", "-Xlinker", "-rpath",
            "-Xlinker", "@loader_path", APPLE / "Mac/HostServices.swift", "-o", output)
        binaries.append(output)
    library = frameworks / name
    universal(library, binaries)
    sign(library)
    run("ditto", "--norsrc", "--noextattr", framework, frameworks / "Sparkle.framework")


def service_policy_smoke(work, framework):
    with tempfile.TemporaryDirectory(prefix="service-policy-", dir=work) as temp:
        home = Path(temp)
        env = minimal_environment(home, home)
        run(sys.executable, "-B", APPLE / "Mac/test_candidate.py", cwd=home, env=env, timeout=20)
        tool = home / "HostPolicyTests"
        run("xcrun", "--sdk", "macosx", "swiftc", "-j2", "-O", "-parse-as-library",
            "-target", platform.machine() + "-apple-macosx14.0", "-swift-version", "6",
            "-warnings-as-errors", "-F", framework.parent, "-framework", "Sparkle",
            "-Xlinker", "-rpath", "-Xlinker", framework.parent,
            APPLE / "Mac/HostServices.swift", APPLE / "Mac/HostPolicyTests.swift", "-o", tool)
        run(tool, home, cwd=home, env=env, timeout=20)


def app_info(version, marketing, number, updates=None):
    return {
        "CFBundleIdentifier": IDENTITY, "CFBundleName": APP, "CFBundleDisplayName": APP,
        "CFBundlePackageType": "APPL", "CFBundleExecutable": "coderim-desktop",
        "CFBundleIconFile": "AppIcon.icns", "CFBundleVersion": number,
        "CFBundleShortVersionString": marketing, "CFBundleDevelopmentRegion": "en",
        "CFBundleInfoDictionaryVersion": "6.0", "CFBundleLocalizations": ["en", "ko"],
        "CFBundleURLTypes": [{"CFBundleURLName": IDENTITY + ".usage",
                              "CFBundleURLSchemes": ["coderim-preview"], "CFBundleTypeRole": "Viewer"}],
        "LSMinimumSystemVersion": "14.0", "LSUIElement": True,
        "NSAppleEventsUsageDescription": "When you click a session, CodeRim can ask your terminal to select the matching tab.",
        "NSHighResolutionCapable": True, "NSPrincipalClass": "NSApplication",
        "CodeRimPreviewVersion": version,
        **(channel() if updates is None else updates),
    }


def sign(target, entitlements=None):
    flags = [] if entitlements is None else ["--entitlements", entitlements]
    run("codesign", "--force", "--timestamp=none", "--sign", "-", *flags, target)


def widget_entitlements():
    return {
        "com.apple.security.app-sandbox": True,
        "com.apple.security.temporary-exception.files.home-relative-path.read-only": [
            "/Library/Application Support/CodeRim Preview/Companion/snapshot.json"
        ],
    }


def package(work, outputs, extension, version, marketing, number, test_homebrew=False, updates=None):
    app = work / (APP + ".app")
    contents = app / "Contents"
    contents.mkdir(parents=True)
    info = app_info(version, marketing, number, updates)
    (contents / "Info.plist").write_bytes(plistlib.dumps(info))
    build_manifest(work, outputs, version, info)
    for folder, executable in [
        ("MacOS", "coderim-desktop"),
        ("Helpers", "coderim-preview"),
        ("Helpers", "coderim-claude-bridge"),
    ]:
        target = contents / folder / executable
        universal(target, [directory / executable for directory in outputs])
        target.chmod(0o755)
        sign(target)
    plugin = contents / "PlugIns" / extension.name
    shutil.copytree(extension, plugin)
    entitlements = work / "Widget.entitlements"
    entitlements.write_bytes(plistlib.dumps(widget_entitlements()))
    sign(plugin, entitlements)
    framework, signer, license_path = sparkle(work)
    host_services(work, contents / "Frameworks", framework)
    stage_resources(contents / "Resources", license_path)
    # macOS seals scripts as resources. Signing them as nested code in
    # Helpers would put their detached signatures in nonportable xattrs.
    for name in LAUNCHERS:
        target = contents / "Resources" / name
        shutil.copyfile(APPLE / "Mac" / name, target)
        target.chmod(0o755)
    host_entitlements = work / "Preview.entitlements"
    host_entitlements.write_bytes(plistlib.dumps({"com.apple.security.automation.apple-events": True}))
    sign(app, host_entitlements)
    expected = verify(app, version, updates)
    archive = work / f"CodeRim-Preview-{version}-macOS-universal.zip"
    run("ditto", "-c", "-k", "--keepParent", "--norsrc", "--noextattr", app, archive)
    check_archive(archive, app.name)
    test_archive_signature(signer, archive)
    service_policy_smoke(work, framework)
    service_smoke(work, framework, signer, archive)
    # Validate a fresh extraction, since extension metadata and Sparkle
    # symlinks must survive archiving. Only synthetic profiles are used.
    installed = work / "isolated-install"
    run("ditto", "-x", "-k", archive, installed)
    verify(installed / app.name, version, updates, expected)
    smoke(work, installed / app.name, version)
    image = distribution(work, app, archive, version, lambda path: verify(path, version, updates, expected),
                         test_homebrew=test_homebrew)
    test_archive_signature(signer, image)
    print("PASS ad-hoc signed universal app", app)
    print("PASS local archive", archive)


def check_archive(archive, name):
    with zipfile.ZipFile(archive) as files:
        entries = files.namelist()
    validate(entries and len(set(entries)) == len(entries)
             and all(entry.startswith(name + "/")
                     and not {"", ".", ".."}.intersection(entry.rstrip("/").split("/")) for entry in entries),
             "Expected a single preview application in the ZIP")


def bundle_tree(app):
    # The volume and Homebrew may change metadata such as extended attributes.
    # Preserve the bytes, executable flags and relative framework link targets.
    validate(app.is_dir() and not app.is_symlink(), "Missing preview application")
    framework = app / "Contents/Frameworks/Sparkle.framework"
    tree = {}
    for path in app.rglob("*"):
        name = path.relative_to(app).as_posix()
        if path.is_symlink():
            target = path.readlink()
            validate(framework in path.parents and not target.is_absolute()
                     and path.exists() and path.resolve().is_relative_to(framework.resolve()),
                     "Unexpected bundle link " + name)
            tree[name] = ("link", str(target))
        elif not path.is_dir():
            validate(path.is_file(), "Unexpected bundle entry " + name)
            tree[name] = ("file", path.stat().st_mode & 0o111, digest(path))
    return tree


def verify_info(info, widget, version, updates=None):
    marketing, number = version_fields(version)
    # Comparing serialized plists distinguishes booleans from integers.
    validate(plistlib.dumps(info) == plistlib.dumps(app_info(version, marketing, number, updates)),
             "Unexpected app identity, version, URL scheme or appcast configuration")
    fields = {
        "CFBundleIdentifier": IDENTITY + ".widget", "CFBundleExecutable": WIDGET,
        "CFBundlePackageType": "XPC!", "CFBundleVersion": number,
        "CFBundleShortVersionString": marketing,
        "NSExtension": {"NSExtensionPointIdentifier": "com.apple.widgetkit-extension"},
    }
    validate(all(widget.get(key) == value for key, value in fields.items()),
             "Unexpected preview widget identity or version")


def verify_local_signature(file, identifier=None):
    for arch in ARCHES:
        details = run("codesign", "--display", "--verbose=2", "--arch", arch, file,
                      text=True, capture_output=True).stderr.splitlines()
        validate("Signature=adhoc" in details
                 and (identifier is None or "Identifier=" + identifier in details),
                 f"Unexpected preview signature for {file.name} ({arch})")
        if identifier in (IDENTITY, IDENTITY + ".widget"):
            output = run("codesign", "--display", "--xml", "--arch", arch, "--entitlements", "-", file,
                         capture_output=True).stdout
            expected = (widget_entitlements() if identifier == IDENTITY + ".widget"
                        else {"com.apple.security.automation.apple-events": True})
            validate(plistlib.dumps(plistlib.loads(output)) == plistlib.dumps(expected),
                     f"Unexpected entitlements for {identifier} ({arch})")


def verify(app, version, updates=None, expected=None):
    contents = app / "Contents"
    observed = bundle_tree(app)
    if expected is not None:
        validate(observed == expected, "Installed files differ from the original preview application")
    run("codesign", "--verify", "--deep", "--strict", "--all-architectures", app)
    info = plistlib.loads((contents / "Info.plist").read_bytes())
    for name in LAUNCHERS:
        helper = contents / "Resources" / name
        validate(not helper.is_symlink() and helper.stat().st_mode & 0o777 == 0o755
                 and helper.read_bytes() == (APPLE / "Mac" / name).read_bytes(),
                 "Modified launcher " + name)
    widget_path = contents / "PlugIns" / (WIDGET + ".appex")
    widget_info = plistlib.loads((widget_path / "Contents/Info.plist").read_bytes())
    verify_info(info, widget_info, version, updates)
    sparkle_binary = contents / "Frameworks/Sparkle.framework/Sparkle"
    for file, identifier in [
        (contents / "MacOS/coderim-desktop", IDENTITY), (contents / "Helpers/coderim-preview", None),
        (contents / "Helpers/coderim-claude-bridge", None),
        (contents / "Frameworks/libCodeRimHostServices.dylib", None),
        (sparkle_binary, None), (widget_path / "Contents/MacOS" / WIDGET, IDENTITY + ".widget"),
    ]:
        validate(file.is_file() and file.stat().st_mode & 0o111, "Not executable: " + file.name)
        ensure_universal(file)
        check_runtime(file)
        if file == sparkle_binary:
            validate(digest(file) == FRAMEWORK_SHA, "Unexpected packaged Sparkle binary")
        else:
            verify_local_signature(file, identifier)
    for asset in ["AppIcon.icns", "LICENSE", "NOTICE.txt", "providers.json", "pricing.json", "ThirdPartyLicenses/crates.json",
                  "ThirdPartyLicenses/Sparkle.txt", "ThirdPartyLicenses/CodexBar.txt"]:
        validate((contents / "Resources" / asset).stat().st_size > 0, f"Missing {asset}")
    return observed


def smoke_launchers(work, contents):
    # Invoke only relocated shell scripts and a dummy argument recorder.
    # Never open Terminal or use the real desktop binary for this check.
    with tempfile.TemporaryDirectory(prefix="launcher test ", dir=work) as temp:
        root = Path(temp)
        dummy = root / "Test With Spaces.app/Contents/MacOS/coderim-desktop"
        dummy.parent.mkdir(parents=True)
        dummy.write_text("#!/bin/sh\nset -eu\nprintf '%s\\n' \"$@\"\n")
        dummy.chmod(0o755)
        helpers = dummy.parent.parent / "Resources"
        helpers.mkdir()
        for name, provider in LAUNCHERS.items():
            command = helpers / name
            shutil.copy2(contents / "Resources" / name, command)
            args = run(command, cwd=root, env=minimal_environment(root, root),
                       capture_output=True, timeout=5, text=True).stdout.splitlines()
            validate(args == ["--run-selected", provider], "Wrong launcher arguments")
    print("PASS both Terminal wrappers, paths with spaces and exact arguments")


def smoke_appkit(desktop, env, work):
    """Report the stuck main thread of this synthetic test on hosted Macs."""
    with subprocess.Popen([desktop, "--self-test"], env=env) as process:
        try:
            code = process.wait(timeout=600)
        except subprocess.TimeoutExpired:
            try:
                if os.environ.get("GITHUB_ACTIONS") == "true" and process.poll() is None:
                    report = work / "appkit-timeout.txt"
                    run("/usr/bin/sample", process.pid, 1, 10, "-file", report, timeout=15)
                    stack = report.read_text(errors="replace").partition("Call graph:")[2]
                    print("\n".join(stack.splitlines()[:60]), file=sys.stderr, flush=True)
            except (OSError, subprocess.SubprocessError) as error:
                print(f"AppKit sample unavailable: {error}", file=sys.stderr)
            finally:
                process.kill()
            raise
        if code:
            raise subprocess.CalledProcessError(code, process.args)


def smoke(work, app, version):
    contents = app / "Contents"
    smoke_launchers(work, contents)
    desktop = contents / "MacOS/coderim-desktop"
    helper = contents / "Helpers/coderim-claude-bridge"
    profile = work / "synthetic-home"
    protected = {
        "Library/LaunchAgents/dev.codexmeter.CodexMeter.plist": b"<synthetic-login/>",
        "Library/Preferences/widget-selections.json":
            b'{"CodexMeterUsageWidget":"codex","CodexMeterLimitsWidget":"claude"}',
        ".claude/settings.json": b'{"statusLine":{"command":"synthetic status"}}',
        "Library/Application Support/CodexMeter/Companion/snapshot.json": b"original snapshot",
    }
    for name, value in protected.items():
        path = profile / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(value)
    binary_folder = profile / ".local/bin"
    binary_folder.mkdir(parents=True)
    old = binary_folder / "coderim"
    old.symlink_to("/synthetic/CodeRimCLI")
    preview = profile / "preview"
    preview.mkdir()
    env = {
        **minimal_environment(profile, profile), "CLAUDE_CONFIG_DIR": str(profile / ".claude"),
        "CODERIM_PREVIEW_DATA_DIR": str(preview), "TZ": "UTC",
    }
    env.pop("CODERIM_MACOS_TEST_CAPTURE_DIR", None)
    cli = change(app, binary_folder, True)
    validate(version in read(desktop, "--version", env=env), "Wrong bundled desktop version")
    validate(version in read(cli, "--version", env=env), "Wrong bundled CLI version")
    run(sys.executable, "-B", RUST / "compat/baseline/macos/verify.py", "--cli", cli,
        env=env, timeout=90)
    capture = {**env, "CODERIM_MACOS_TEST_CAPTURE_DIR": str(work / "appkit")}
    for context in [capture, env]:
        # Includes 24 native animated sheet round trips and the full
        # accessibility/restoration matrix with and without capture.
        print(f"Checking packaged AppKit controls (capture={context is capture})", flush=True)
        smoke_appkit(desktop, context, work)
    flow = work / "desktop-flow"
    run(desktop, "--self-test-flow", flow, env=capture, timeout=90)
    run(desktop, "--self-test-layout", work / "layout-flow", env=capture, timeout=180)
    # Pass synthetic projections from the provider tests to the extracted app.
    # The helper also compares both CLI profiles with the original counters.
    run(sys.executable, "-B", RUST / "compat/catalog.py", desktop,
        "--output", work / "packaged-catalog", timeout=600)
    published = json.loads((flow / "snapshot.json").read_bytes())
    totals = {p["id"]: p["localUsage"]["totals"]["all-time"]["totalTokens"]
              for p in published["providers"] if p.get("localUsage")}
    validate(totals == {"codex": 1200, "claude": 200}, "Packaged native flow produced unexpected values")
    # Re-run migration and recovery against the two extracted executables,
    # including stale, changed-after-preview, and post-migration records.
    tools = work / "packaged-tests"
    tools.mkdir()
    (tools / "coderim-desktop").symlink_to(desktop)
    (tools / "coderim-preview").symlink_to(contents / "Helpers/coderim-preview")
    (tools / "coderim-claude-bridge").symlink_to(helper)
    run(sys.executable, "-B", RUST / "compat/desktop.py", tools, "-v", env=env, timeout=180)
    run(desktop, "--scan", RUST / "compat/baseline/macos/inputs", "--zone", "UTC",
        "--as-of", "2026-01-15T12:00:00Z", env=env, timeout=60, capture_output=True)
    report = json.loads(read(cli, "usage", "--format", "json", env=env))
    codex = next(row for row in report["providers"] if row["id"] == "codex")
    validate(codex["localUsage"]["totals"]["today"]["totalTokens"] == 1200,
             "Wrong packaged CLI token counts")
    limits = preview / "Claude/ClaudeLimits.json"
    sample = b'{"session_id":"fixture-a","rate_limits":{"five_hour":{"used_percentage":32}}}'
    run(helper, "--output", limits, input=sample, env=env, capture_output=True, timeout=10)
    validate(not limits.exists(), "Unscoped Claude usage was saved")
    (profile / ".claude/.claude.json").write_text(json.dumps({"oauthAccount": {
        "emailAddress": "fixture@example.invalid", "organizationUuid": "test-org", "accountUuid": "fixture"
    }}))
    run(helper, "--session-mac", input=b'{"session_id":"fixture-a"}', env=env, capture_output=True, timeout=10)
    run(helper, "--output", limits, input=sample,
        env=env, capture_output=True, timeout=10)
    validate(json.loads(limits.read_bytes())["fiveHour"]["usedPercentage"] == 32,
             "Wrong packaged status-line report")
    change(app, binary_folder, False)
    validate(not cli.is_symlink() and old.readlink() == Path("/synthetic/CodeRimCLI"),
             "Legacy CLI symlink changed")
    cli.symlink_to("/unrelated")
    try:
        change(app, binary_folder, True)
    except FileExistsError:
        pass
    else:
        raise RuntimeError("Overwrote unrelated CLI link")
    validate(cli.readlink() == Path("/unrelated"), "Unrelated CLI link was changed")
    for name, value in protected.items():
        validate((profile / name).read_bytes() == value, f"Changed synthetic sentinel {name}")
    print("PASS isolated install, relaunch, synthetic scan, CLI install/removal, helper and legacy sentinels")


if __name__ == "__main__":
    main()

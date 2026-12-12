#!/usr/bin/env python3
"""Package one local candidate, then install and verify it in disposable directories."""
import argparse
from concurrent.futures import ThreadPoolExecutor
import hashlib
import json
import os
import platform
from pathlib import Path
import plistlib
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[2]


def sha256(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def verify_existing_packages(packages, version, bundle_id):
    # Bind both downloaded containers to the manifest and installation report from the producer.
    if not version or Path(version).name != version:
        raise ValueError("Invalid package version")
    hashes = {suffix: sha256(packages / f"CodeRim-{version}.{suffix}") for suffix in ("zip", "dmg")}
    lines = [f"{digest}  CodeRim-{version}.{suffix}" for suffix, digest in hashes.items()]
    if sorted((packages / "SHA256SUMS.txt").read_text().splitlines()) != sorted(lines):
        raise ValueError("Package checksums differ from the ZIP and DMG")
    producer = json.loads((packages / "verified.json").read_bytes())
    if producer["bundleID"] != bundle_id or producer["version"] != version:
        raise ValueError("Unexpected producer bundle identity or version")
    for suffix, digest in hashes.items():
        if producer["installations"][suffix]["packageSha256"] != digest:
            raise ValueError(f"The {suffix} differs from the producer's verified package")
    return hashes, producer["installations"]["zip"]["version"]


def verify_install(installed, original_hash, cli_version, widget_hash, require_rust_widget, restart_hash, rename_hash):
    executable = installed / "Contents/MacOS/CodeRim"
    if sha256(executable) != original_hash:
        raise ValueError("Installed executable differs from the candidate")
    subprocess.run(["codesign", "--verify", "--deep", "--strict", installed], check=True)
    widget = installed / "Contents/PlugIns/CodeRimWidget.appex/Contents/MacOS/CodeRimWidget"
    if sha256(widget) != widget_hash:
        raise ValueError("Installed widget differs from the candidate")
    companions = [executable, widget]
    if restart_hash:
        restart = installed / "Contents/Helpers/CodeRimRestart"
        if not restart.is_symlink() or os.readlink(restart) != "CodeRimCLI":
            raise ValueError("Restart must launch the signed companion inside the same bundle")
        if sha256(restart) != restart_hash or not os.access(restart, os.X_OK):
            raise ValueError("Installed restart helper differs from the candidate")
        subprocess.run(["codesign", "--verify", "--strict", restart], check=True)
        if subprocess.run([restart], check=False).returncode != 64:
            raise ValueError("Installed restart helper accepted an empty invocation")
        companions.append(restart)
    if rename_hash:
        rename = installed / "Contents/Helpers/CodeRimRename"
        if not rename.is_symlink() or os.readlink(rename) != "CodeRimCLI" or sha256(rename) != rename_hash:
            raise ValueError("Rename must point to the signed CLI in the installed bundle")
        subprocess.run(["codesign", "--verify", "--strict", rename], check=True)
        if subprocess.check_output([rename, "--protocol-version"]) != b"coderim-rename-v1\n":
            raise ValueError("Installed rename helper differs from the expected protocol")
    for arch in ["arm64", "x86_64"]:
        for binary in companions:
            subprocess.run(["lipo", binary, "-verify_arch", arch], check=True)
        if require_rust_widget:
            symbols = subprocess.check_output(["nm", "-arch", arch, "-gU", widget], text=True)
            dependencies = subprocess.check_output(["otool", "-arch", arch, "-L", widget], text=True)
            if "_cr_widget_stale_states" not in symbols or "libsqlite3" in dependencies:
                raise ValueError(f"Unexpected Rust WidgetKit linkage in {arch}")
    cli = installed / "Contents/Helpers/CodeRimCLI"
    version = subprocess.check_output([cli, "--version"], text=True).strip()
    if version != cli_version:
        raise ValueError(f"Unexpected installed CLI version {version!r}")
    subprocess.run(["python3", ROOT / "Tests/Scripts/companion_cli_tests.py", cli], check=True)
    return {"executableSha256": original_hash, "widgetSha256": widget_hash,
            "restartHelperSha256": restart_hash, "renameHelperSha256": rename_hash, "verifiedRustWidget": require_rust_widget, "version": version}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("app", type=Path)
    parser.add_argument("output", type=Path, help="new directory for archives and evidence")
    parser.add_argument("--require-rust-widget", action="store_true", help="verify the Rust timeline symbol in both slices")
    parser.add_argument("--require-restart-helper", action="store_true")
    parser.add_argument("--require-rename-helper", action="store_true")
    parser.add_argument("--existing-packages", type=Path,
                        help="Install the previously built ZIP and DMG without repackaging the candidate")
    args = parser.parse_args()
    app = args.app.resolve(strict=True)
    info = plistlib.loads((app / "Contents/Info.plist").read_bytes())
    version = info["CFBundleShortVersionString"]
    restart = app / "Contents/Helpers/CodeRimRestart"
    restart_hash = sha256(restart) if args.require_restart_helper or restart.exists() else None
    rename = app / "Contents/Helpers/CodeRimRename"
    rename_hash = sha256(rename) if args.require_rename_helper or rename.exists() else None
    original_hash = sha256(app / "Contents/MacOS/CodeRim")
    output = args.output.resolve()
    output.mkdir(exist_ok=False)
    packages = args.existing_packages.resolve(strict=True) if args.existing_packages else output
    if args.existing_packages is None:
        cli_version = subprocess.check_output([app / "Contents/Helpers/CodeRimCLI", "--version"], text=True).strip()
        subprocess.run([ROOT / "Scripts/package_release.sh"], cwd=ROOT, check=True, env={
            **os.environ, "CODERIM_APP_PATH": str(app), "CODERIM_ARTIFACT_DIR": str(output),
            "CODERIM_VERSION": version,
        })
        subprocess.run(["shasum", "-a", "256", "-c", "SHA256SUMS.txt"], cwd=packages, check=True)
        producer_hashes = None
    else:
        producer_hashes, cli_version = verify_existing_packages(packages, version, info["CFBundleIdentifier"])
    report = {"bundleID": info["CFBundleIdentifier"], "version": version,
              "hostArch": platform.machine(), "installations": {}}
    with tempfile.TemporaryDirectory(prefix="coderim-migration-install-") as work:
        work = Path(work)

        def install(suffix):
            package = packages / f"CodeRim-{version}.{suffix}"
            install_dir = work / suffix
            install_dir.mkdir()
            destination = install_dir / "CodeRim.app"
            if suffix == "zip":
                subprocess.run(["ditto", "-x", "-k", package, install_dir], check=True)
            else:
                mount_point = work / "volume"
                mount_point.mkdir()
                subprocess.run(["hdiutil", "attach", package, "-readonly", "-nobrowse", "-noautoopen",
                                "-mountpoint", mount_point], check=True)
                try:
                    if os.readlink(mount_point / "Applications") != "/Applications":
                        raise ValueError("Unexpected Applications shortcut on the disk image")
                    subprocess.run(["ditto", mount_point / "CodeRim.app", destination], check=True)
                finally:
                    subprocess.run(["hdiutil", "detach", mount_point], check=True)
            widget = app / "Contents/PlugIns/CodeRimWidget.appex/Contents/MacOS/CodeRimWidget"
            result = verify_install(destination, original_hash, cli_version, sha256(widget),
                                    args.require_rust_widget, restart_hash, rename_hash)
            digest = sha256(package)
            if producer_hashes is not None and digest != producer_hashes[suffix]:
                raise ValueError(f"The {suffix} changed during installation")
            result.update({"bytes": package.stat().st_size, "packageSha256": digest})
            return result

        # The two installers use separate directories. Wait for both, including
        # DMG detach, before cleanup or publishing a successful receipt.
        with ThreadPoolExecutor(max_workers=2) as pool:
            checks = {suffix: pool.submit(install, suffix) for suffix in ("zip", "dmg")}
        failures = []
        for suffix, check in checks.items():
            try:
                report["installations"][suffix] = check.result()
            except Exception as error:
                error.add_note(f"While checking the {suffix} installation")
                failures.append(error)
        if len(failures) == 1:
            raise failures[0]
        if failures:
            raise ExceptionGroup("Both package installations failed", failures)
    (output / "verified.json").write_text(json.dumps(report, indent=2) + "\n")


if __name__ == "__main__":
    if sys.argv[1:2] == ["--verify-archives"]:
        parser = argparse.ArgumentParser(description="Verify both producer archives before extracting either of them.")
        parser.add_argument("--verify-archives", type=Path, required=True)
        parser.add_argument("--version", required=True)
        parser.add_argument("--bundle-id", required=True)
        options = parser.parse_args()
        verify_existing_packages(options.verify_archives, options.version, options.bundle_id)
    else:
        main()

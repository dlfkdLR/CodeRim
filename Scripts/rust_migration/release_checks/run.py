"""Run opt-in, local release checks. Results never change the release gates."""
import argparse
from collections import Counter
import hashlib
import importlib
import json
import os
from pathlib import Path
import platform
import re
import stat
import subprocess
import sys
from datetime import datetime, timezone

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
TARGETS = {"macos-arm64": "macos", "macos-x86_64": "macos",
           "windows-x64": "windows", "windows-arm64": "windows", "iphone": "iphone"}
CODES = {"PASS": 0, "FAIL": 1, "BLOCKED": 2, "UNVERIFIED": 3}


def host():
    arch = platform.machine().lower()
    if sys.platform == "darwin" and arch in ("arm64", "x86_64"):
        if arch == "x86_64" and subprocess.run(
                ["/usr/sbin/sysctl", "-n", "sysctl.proc_translated"],
                capture_output=True).stdout.strip() == b"1":
            return None
        return "macos-" + arch
    if sys.platform == "win32":
        import ctypes
        process, native = ctypes.c_ushort(), ctypes.c_ushort()
        if ctypes.windll.kernel32.IsWow64Process2(
                ctypes.c_void_p(-1), ctypes.byref(process), ctypes.byref(native)) and not process.value:
            return {0x8664: "windows-x64", 0xAA64: "windows-arm64"}.get(native.value)
    return None


def digest(path):
    with path.open("rb") as fp:
        return hashlib.file_digest(fp, "sha256").hexdigest()


def fingerprints(base):
    # Fail closed on symlinks and Windows junctions. Never include external files.
    files = {}
    for path in sorted(base.iterdir()):
        info = path.lstat()
        if stat.S_ISLNK(info.st_mode) or getattr(info, "st_file_attributes", 0) & stat.FILE_ATTRIBUTE_REPARSE_POINT:
            raise ValueError("Linked evidence")
        if stat.S_ISDIR(info.st_mode):
            files.update({path.name + "/" + k: v for k, v in fingerprints(path).items()})
        elif stat.S_ISREG(info.st_mode):
            files[path.name] = digest(path)
        else:
            raise ValueError("Unexpected file")
    return files


def status(rows):
    if not isinstance(rows, list) or not rows:
        raise ValueError("No checks reported")
    for row in rows:
        if not isinstance(row, dict) or row.get("status") not in CODES or any(
                not isinstance(row.get(k), str) or not row[k].strip() for k in ("name", "detail")):
            raise ValueError("Invalid check record")
    return next(s for s in ("FAIL", "BLOCKED", "UNVERIFIED", "PASS")
                if any(row["status"] == s for row in rows))


def show_gates(number):
    data = json.loads((HERE / "gates.json").read_bytes())
    rows = data["gates"]
    if [g["id"] for g in rows] != list(range(1, 24)):
        raise ValueError("Expected the original 23 gates")
    print(data["scope"])
    counts = Counter(g["state"] for g in rows)
    print(" · ".join(f"{k} {v}" for k, v in counts.items()))
    for g in rows:
        if not number or number == g["id"]:
            print(f"{g['id']:2}  {g['state']}  {g['name']}  [{g['tracks']}]")
            if number:
                print(json.dumps(g, ensure_ascii=False, indent=2))
    return 0


def verify(root):
    # Recompute names locally. Never use a path supplied inside a report for IO.
    path = root / "report.json"
    info = path.lstat()
    if (not stat.S_ISREG(info.st_mode) or info.st_size > 32 * 1024 * 1024
            or getattr(info, "st_file_attributes", 0) & stat.FILE_ATTRIBUTE_REPARSE_POINT):
        raise ValueError("Invalid report")
    report = json.loads(path.read_bytes())
    files = fingerprints(root)
    files.pop("report.json")
    files.pop("report.sha256")
    if ((root / "report.sha256").stat().st_size != 65
            or (root / "report.sha256").read_bytes() != (digest(path) + "\n").encode("ascii")):
        raise ValueError("Changed report")
    # Each adapter deliberately leaves part of the release scope open.
    if not isinstance(report.get("results"), dict):
        raise ValueError("Missing results")
    tools = report["toolSHA256"]
    expected = {"run.py", TARGETS[report["platform"]] + ".py"}
    results = report["results"]
    verdict = status(results["checks"])
    if type(report["schema"]) is not int:
        raise ValueError("Invalid schema")
    if report["schema"] == 2:
        # Only a requested tray source probe uses this schema, even when
        # collection stopped before restore. No paths come from the report.
        if (TARGETS[report["platform"]] != "windows" or "physicalWpfOnly" in results
                or "wpfInputs" in results or not isinstance(tools, dict)):
            raise ValueError("Invalid tray metadata")
        import windows_pair
        inputs = results.get("trayInputs")
        if (not isinstance(inputs, dict) or inputs.get("verifier") != tools.get("windows_pair.py")
                or inputs.get("verifier") != digest(HERE / "windows_pair.py")
                or inputs.get("expectedFeed") != windows_pair.FEED):
            raise ValueError("Missing or inconsistent tray inputs")
        expected.add("windows_pair.py")
    elif report["schema"] != 1 or "trayInputs" in results:
        raise ValueError("Unexpected report schema or tray metadata")
    # Older collectors used schema 1 for all measurements. A current
    # Windows report must not lose its tray inputs by changing the schema.
    if (TARGETS[report["platform"]] == "windows" and isinstance(tools, dict)
            and (report["schema"] == 2 or tools.get("run.py") == digest(Path(__file__)))):
        import windows
        passed = any(row["name"] == windows.TRAY_NAME and row["status"] == "PASS" for row in results["checks"])
        if passed and "tray.json" not in files:
            raise ValueError("Missing successful tray evidence")
        if "tray.json" in files and report["schema"] != 2:
            raise ValueError("Missing tray metadata for this collector")
    if results.get("physicalWpfOnly") is True:
        inputs = report["results"].get("wpfInputs")
        if (TARGETS[report["platform"]] != "windows" or not isinstance(tools, dict)
                or inputs is not None and (not isinstance(inputs, dict) or inputs.get("verifier") != tools.get("windows_pair.py"))):
            raise ValueError("Mismatched source comparison metadata")
        expected.add("windows_pair.py")
    if (not isinstance(tools, dict) or set(tools) != expected
            or not all(isinstance(d, str) and re.fullmatch("[0-9a-f]{64}", d) for d in tools.values())
            or not all(isinstance(report[key], str) and report[key].strip() for key in (
                "startedUTC", "endedUTC", "hostOS", "systemVersion"))
            or report["status"] == "PASS"):
        raise ValueError("Invalid metadata or unsupported release verdict")
    if (report["platform"] not in TARGETS
            or report["status"] != verdict
            or report["evidenceSHA256"] != files):
        raise ValueError("Incomplete evidence")
    print("Local inventory matches the report. This is not a signature or a release verdict.")
    return CODES[report["status"]]


def utc():
    return datetime.now(timezone.utc).isoformat(timespec="seconds")


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    mode = ap.add_mutually_exclusive_group()
    mode.add_argument("--status", action="store_true", help="Show the 23 recorded conditions")
    mode.add_argument("--gate", type=int, choices=range(1, 24), metavar="1..23")
    mode.add_argument("--verify", type=Path, help="Recheck a prior output directory")
    mode.add_argument("--plan", action="store_true", help="Print the procedure without launching any app")
    ap.add_argument("--platform", choices=tuple(TARGETS))
    ap.add_argument("--reference", type=Path)
    ap.add_argument("--candidate", type=Path)
    ap.add_argument("--output", type=Path, help="A new directory, never overwritten")
    ap.add_argument("--repo", type=Path, default=ROOT, help="CodeRim migration checkout")
    ap.add_argument("--isolated-desktop", action="store_true",
                    help="Confirm use of an isolated interactive test account with synthetic data")
    ap.add_argument("--reference-source", type=Path, help="v2.1.41 checkout for the Windows tray comparison")
    ap.add_argument("--wpf-only", nargs=2, metavar=("COMMIT", "FEED"),
                    help="Only the offline Windows source comparison, using the full candidate SHA and local NuGet folder")
    ap.add_argument("--device", help="Optional test iPhone identifier")
    ap.add_argument("--package-bridge", nargs=2, metavar=("ARCHIVE", "SHA256"))
    ap.add_argument("--mac-only", choices=("settings", "recovery"),
                    help="Run only the two Settings suites or recovery alerts on an isolated Mac")
    ap.add_argument("--settings-first", choices=("reference", "candidate"),
                    help="Mac only. First app in Dark, then reverse the order in Light")
    ap.add_argument("--recovery-first", choices=("published", "candidate"),
                    help="First macOS recovery probe with --package-bridge (default: published)")
    args = ap.parse_args(argv)
    sys.path.insert(0, str(HERE))
    if args.wpf_only and (args.status or args.gate or args.verify):
        ap.error("--wpf-only requires a plan or a measurement")
    if (args.mac_only or args.settings_first) and (args.status or args.gate or args.verify):
        ap.error("Mac check options require a plan or a measurement")
    if args.status or args.gate:
        return show_gates(args.gate)
    if args.verify:
        try:
            return verify(args.verify.resolve(strict=True))
        except (OSError, ValueError, TypeError, KeyError, ImportError):
            print("Incomplete or changed evidence.", file=sys.stderr)
            return 1

    args.platform = args.platform or host()
    if args.platform not in TARGETS:
        ap.error("Use native Python on a supported host, or choose --platform for --plan.")
    desktop = args.platform != "iphone"
    if (args.mac_only or args.settings_first) and TARGETS[args.platform] != "macos":
        ap.error("--mac-only and --settings-first are only supported on macOS")
    if args.mac_only == "settings" and (args.recovery_first or args.package_bridge):
        ap.error("Recovery options are incompatible with --mac-only settings")
    if args.mac_only == "recovery":
        if args.settings_first:
            ap.error("--settings-first is incompatible with --mac-only recovery")
        if not (args.plan or args.package_bridge):
            ap.error("--mac-only recovery requires --package-bridge ARCHIVE SHA256")
    # The physical adapter gives tools a clean environment. Reject CI overrides before that boundary.
    if args.settings_first and not args.plan and any(k in os.environ for k in ("CI", "GITHUB_ACTIONS", "GITHUB_RUN_NUMBER")):
        ap.error("Cannot override CI Settings order")
    if args.package_bridge and TARGETS[args.platform] != "macos":
        ap.error("--package-bridge is only supported on macOS")
    if args.recovery_first and (TARGETS[args.platform] != "macos" or not (args.plan or args.package_bridge)):
        ap.error("--recovery-first requires a macOS plan or --package-bridge")
    if args.reference_source:
        if TARGETS[args.platform] != "windows":
            ap.error("--reference-source is only supported on Windows")
        args.reference_source = args.reference_source.expanduser().absolute()
    if args.device and desktop:
        ap.error("--device is only supported for iPhone evidence")
    root = args.repo.expanduser() if args.wpf_only else args.repo.expanduser().resolve()
    adapter = importlib.import_module(TARGETS[args.platform])
    if args.wpf_only:
        revision, feed = args.wpf_only
        if (TARGETS[args.platform] != "windows" or args.reference_source
                or not re.fullmatch("[0-9a-f]{40}", revision) or revision == adapter.PUBLIC):
            ap.error("--wpf-only requires Windows and a full candidate commit, without --reference-source")
        args.wpf_only = (revision, Path(feed).expanduser().absolute())
    if args.plan:
        print("\n".join(adapter.plan(args, root)))
        return 0
    if desktop and (host() != args.platform or not args.isolated_desktop):
        ap.error("Use native Python on the requested desktop in a dedicated account with --isolated-desktop.")
    if not args.reference or not args.candidate:
        ap.error("--reference and --candidate are required")
    if args.wpf_only:
        import windows_pair
        try:
            args.wpf_temp = windows_pair.preflight(args)
        except (OSError, ValueError, KeyError, subprocess.SubprocessError):
            ap.error("Use a disconnected Windows 11 standard user console and unlinked paths on local fixed disks.")
        root = root.resolve(strict=True)
    for key in ("reference", "candidate"):
        value = getattr(args, key).expanduser()
        if not value.exists() or value.is_symlink() or (
                getattr(value.lstat(), "st_file_attributes", 0) & stat.FILE_ATTRIBUTE_REPARSE_POINT):
            ap.error(f"Missing or linked --{key} input")
        setattr(args, key, value.resolve(strict=True))
    if args.reference.samefile(args.candidate):
        ap.error("Use separate reference and candidate inputs")
    if not (root / "Scripts/rust_migration").is_dir():
        ap.error("Missing helper scripts. Supply --repo with the migration checkout.")
    output = args.output or Path.home() / ("CodeRim-" + args.platform + "-" +
                                         datetime.now().strftime("%Y%m%d-%H%M%S"))
    if os.path.lexists(output.expanduser()):
        ap.error("Output already exists. Choose a new directory.")
    output = output.expanduser().resolve()
    protected = [HERE]
    for src in (args.reference, args.candidate):
        protected.append(src if src.is_dir() else src.parent)
    if args.reference_source:
        protected.extend((root, args.reference_source.resolve()))
    if args.wpf_only:
        feed = args.wpf_only[1]
        if not feed.is_dir() or feed.resolve() != feed or feed.is_symlink() or (
                getattr(feed.lstat(), "st_file_attributes", 0) & stat.FILE_ATTRIBUTE_REPARSE_POINT):
            ap.error("Supply an unlinked, local directory of trusted offline NuGet packages")
        protected.extend((root, feed))
    if any(output.is_relative_to(src) for src in protected):
        ap.error("Output must be outside the inputs and the tool directory")
    tray_inputs = None
    if args.reference_source:
        args.tray_feed = adapter.tray_feed()
        try:
            import windows_pair
            tray_inputs = dict(verifier=digest(HERE / "windows_pair.py"), expectedFeed=windows_pair.FEED)
            # A missing feed still yields the usual tray failure after package smoke.
            if not windows_pair._fixed(args.tray_feed, new=True):
                raise ValueError("Invalid tray feed")
        except (OSError, ValueError, ImportError):
            ap.error("Use the complete kit and an absolute, unlinked tray feed path on a local fixed disk.")
        if output.is_relative_to(args.tray_feed.resolve()):
            ap.error("Output must be outside the tray feed")
    output.mkdir(mode=0o700, parents=True, exist_ok=False)
    print(f"Evidence directory  {output}", flush=True)
    started = utc()
    try:
        results = adapter.run(args, root, output)
        verdict = status(results["checks"])
        if verdict == "PASS":
            raise ValueError("Adapter omitted unverified release scope")
        json.dumps(results, allow_nan=False)
    except (Exception, KeyboardInterrupt) as ex:
        verdict = "FAIL"
        results = {"checks": [{"name": "collection", "status": verdict,
                               "detail": f"Incomplete collection ({type(ex).__name__}). Inspect local logs."}]}
    try:
        files = fingerprints(output)
        if {"report.json", "report.sha256"} & files.keys():
            raise ValueError("Reserved file")
        tools = [Path(__file__), Path(adapter.__file__)]
        if args.wpf_only:
            results["physicalWpfOnly"] = True
        if tray_inputs:
            results["trayInputs"] = tray_inputs
        if args.wpf_only or tray_inputs:
            tools.append(HERE / "windows_pair.py")
        report = dict(schema=2 if tray_inputs else 1, platform=args.platform, startedUTC=started, endedUTC=utc(),
                      hostOS=platform.system(), systemVersion=platform.release(),
                      toolSHA256={f.name: digest(f) for f in tools},
                      status=verdict, results=results, evidenceSHA256=files)
        with (output / "report.json").open("x", encoding="utf-8") as fp:
            json.dump(report, fp, indent=2, ensure_ascii=False, allow_nan=False)
            fp.write("\n")
        with (output / "report.sha256").open("xb") as fp:
            fp.write((digest(output / "report.json") + "\n").encode("ascii"))
    except (OSError, ValueError):
        print("Could not finalize the local evidence inventory.", file=sys.stderr)
        return 1
    for item in results["checks"]:
        print(f"{item['status']}  {item['name']}  {item['detail']}")
    return CODES[verdict]


if __name__ == "__main__":
    raise SystemExit(main())

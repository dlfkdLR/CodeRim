"""Additional 26-pair source check in a disposable, disconnected Windows session."""

from concurrent.futures import ThreadPoolExecutor
import ctypes
import hashlib
import io
import json
import os
from pathlib import Path
import re
import runpy
import shutil
import subprocess
import sys
import tempfile

if __name__ == "__main__":  # The isolated child starts with Python -I.
    sys.path.insert(0, str(Path(__file__).resolve().parent))

import windows as win


CAPTURE = "Windows/tests/CodeRim.WindowCapture"
SOURCES = ("Windows/src", "Windows/Directory.Build.props", "Windows/Directory.Build.targets",
           "Sources/CodeRim/Resources/ProviderScripts")
ROLES = ("release", "candidate")
# Complete 13-package offline input for the reviewed SDK, keyed by lowercase filename.
FEED = "16b0492d168d6e005031ff4cf2349bd39ae9d5eef29d1aab758117570f5f8a19"
NAME = "26 physical source pairs"
BUILT = ("probe", "release/source", "candidate/source", "release/app", "candidate/app")


def _snapshot(git, checkout, revision, dest, env):
    """Read Git blobs, never ignored build products or files from a dirty checkout."""
    if not re.fullmatch("[0-9a-f]{40}", revision):
        raise ValueError("Expected a full commit")
    selected = SOURCES
    if revision != win.PUBLIC:
        selected += (CAPTURE, "Rust/THIRD-PARTY-NOTICES.txt")

    def read(*args, data=b""):
        return subprocess.check_output(
            [git, "--no-replace-objects", "-C", checkout, *args], input=data, stderr=subprocess.DEVNULL,
            env=dict(env, GIT_TERMINAL_PROMPT="0", GIT_NO_LAZY_FETCH="1", GIT_ALLOW_PROTOCOL="",
                     GIT_CONFIG_NOSYSTEM="1", GIT_CONFIG_GLOBAL=os.devnull), timeout=60)

    if (revision != win.PUBLIC and read("rev-parse", "--verify", "HEAD").strip().decode() != revision
            or read("cat-file", "-t", revision).strip() != b"commit"):
        raise ValueError("Unpinned source revision")
    entries = {}
    for row in read("ls-tree", "-rz", "--full-tree", revision, "--", *selected).split(b"\0"):
        if not row:
            continue
        meta, name = row.decode("ascii").split("\t", 1)
        mode, kind, oid = meta.split()
        if (mode != "100644" or kind != "blob" or not re.fullmatch("[0-9a-f]{40}", oid)
                or not any(name == base or name.startswith(base + "/") for base in selected)
                or any(not re.fullmatch(r"[A-Za-z0-9_.-]+", part) or part.endswith(".") or part.lower() in ("bin", "obj")
                       or part.split(".")[0].upper() in {"CON", "PRN", "AUX", "NUL"}
                       or re.fullmatch(r"(?:COM|LPT)\d", part.split(".")[0], re.I)
                       for part in name.split("/"))):
            raise ValueError("Unexpected source tree entry")
        entries[name] = oid
    required = {"Windows/Directory.Build.props", "Windows/src/CodeRim.Windows/CodeRim.Windows.csproj"}
    if revision != win.PUBLIC:
        required.update({CAPTURE + "/source_pair.py", CAPTURE + "/Program.cs", "Rust/THIRD-PARTY-NOTICES.txt"})
    if not required <= entries.keys() or len({k.lower() for k in entries}) != len(entries):
        raise ValueError("Missing or ambiguous source files")
    objects = io.BytesIO(read("cat-file", "--batch", data="".join(v + "\n" for v in entries.values()).encode()))
    dest.mkdir()
    for name, expected in entries.items():
        oid, kind, length = objects.readline().decode("ascii").split()
        data = objects.read(int(length))
        if (oid != expected or kind != "blob" or len(data) != int(length) or objects.read(1) != b"\n"):
            raise ValueError("Incomplete Git snapshot")
        path = dest / name
        path.parent.mkdir(parents=True, exist_ok=True)
        with path.open("xb") as output:
            output.write(data)
    if objects.read(1):
        raise ValueError("Unexpected Git output")
    return _tree(dest)


def _tree(folder):
    files = {}

    def visit(directory):
        for path in win._plain(directory).iterdir():
            if win._plain(path).is_dir():
                visit(path)
            else:
                files[path.relative_to(folder).as_posix()] = win._sha(path)

    visit(folder)
    if not files:
        raise ValueError("Empty fixture tree")
    return _tree_digest(files)


def _tree_digest(files):
    return hashlib.sha256(json.dumps(files, sort_keys=True).encode()).hexdigest()


def _local_session():
    return (sys.platform == "win32" and sys.getwindowsversion().build >= 22000
            and sys.getwindowsversion().product_type == 1
            and not ctypes.windll.shell32.IsUserAnAdmin()
            and not ctypes.windll.user32.GetSystemMetrics(0x1000)
            and not any(k in ("CI", "GITHUB_ACTIONS") or k.startswith("RUNNER_") for k in os.environ))


def _fixed(path, *, new=False):
    # Do not resolve UNC names, mapped drives or junctions before checking each component.
    if (not path.is_absolute() or not re.fullmatch(r"[A-Za-z]:", path.drive)
            or ".." in path.parts or ctypes.windll.kernel32.GetDriveTypeW(path.anchor) != 3):
        return False
    for component in (*reversed(path.parents), path):
        try:
            win._plain(component)
        except FileNotFoundError:
            return new
    return True


def preflight(args):
    # Check the isolated desktop and network before even resolving an input or output.
    temp = Path(os.environ.get("TEMP", ""))
    if not _local_session() or not _fixed(temp):
        raise ValueError("Use a standard local Windows console and private temporary directory")
    with tempfile.TemporaryDirectory(dir=temp) as space:
        if not _offline(win._environment(Path(space))):
            raise ValueError("Use an offline standard user session")
    paths = (args.repo, args.reference, args.candidate, args.wpf_only[1])
    output = (args.output or Path.home()).expanduser().absolute()
    if not all(_fixed(path.expanduser().absolute()) for path in paths) or not _fixed(output, new=True):
        raise ValueError("Use only local fixed disks")
    return temp


def _tools():
    # Never search the checkout, the current directory, PATH or PATHEXT for build tools.
    programs = Path(os.environ["ProgramFiles"])
    git, sdk = programs / "Git/cmd/git.exe", programs / "dotnet/dotnet.exe"
    if not all(_fixed(path) and path.is_file() for path in (git, sdk)):
        raise ValueError("Require standard native Git and .NET installations")
    return git, sdk


def _offline(env):
    powershell = Path(env["SystemRoot"]) / "System32/WindowsPowerShell/v1.0/powershell.exe"
    check = ("$ErrorActionPreference='Stop'\n"
             "$user=[Security.Principal.WindowsIdentity]::GetCurrent()\n"
             "if ($user.Groups.Value -contains 'S-1-5-32-544') { exit 1 }\n"
             "if ([Net.NetworkInformation.NetworkInterface]::GetIsNetworkAvailable()) { exit 1 }\nexit 0")
    return subprocess.run([powershell, "-NoProfile", "-NonInteractive", "-Command", check],
                          cwd=powershell.parent, env=env, stdin=subprocess.DEVNULL,
                          stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                          timeout=15).returncode == 0


def _configure(root, dotnet, feed, env):
    # Fresh SDK and package directories. The supplied, trusted offline packages
    # are the only restore source, even on a machine with global NuGet settings.
    env.update(PATH=str(dotnet.parent) + os.pathsep + env["PATH"], DOTNET_ROOT=str(dotnet.parent),
               CODERIM_ISOLATED_WPF_ROOT=str(root), NUGET_PACKAGES=str(root / "packages"),
               RestoreConfigFile=str(root / "NuGet.Config"), DOTNET_NOLOGO="1",
               DOTNET_CLI_WORKLOAD_UPDATE_NOTIFY_DISABLE="1", DOTNET_CLI_DO_NOT_USE_MSBUILD_SERVER="1",
               MSBUILDDISABLENODEREUSE="1", UseSharedCompilation="false")
    (root / "global.json").write_text(json.dumps({
        "sdk": {"version": "10.0.100", "rollForward": "latestFeature", "allowPrerelease": False}}))
    # Stop ancestor MSBuild imports at the disposable workspace (the release has no targets file).
    for name in ("Directory.Build.props", "Directory.Build.targets", "Directory.Packages.props"):
        (root / name).write_text("<Project />")
    local = root / "offline"
    local.mkdir()
    for file in win._plain(feed).iterdir():
        if (not win._plain(file).is_file() or not re.fullmatch(r"[a-zA-Z0-9._+-]+\.nupkg", file.name, re.I)):
            raise ValueError("Use a flat trusted NuGet feed")
        with file.open("rb") as src, (local / file.name.lower()).open("xb") as dst:
            shutil.copyfileobj(src, dst)
    if _tree(local) != FEED:
        raise ValueError("Unexpected offline package inventory")
    (root / "NuGet.Config").write_text(
        '<configuration><packageSources><clear/><add key="offline" value="./offline"/>'
        '</packageSources></configuration>')
    return env


def _build_and_compare():
    # Invoked in a separate Python process with a fresh allowlisted environment.
    root = Path.cwd()
    if (not _local_session() or str(root) != os.environ.get("CODERIM_ISOLATED_WPF_ROOT")
            or not _fixed(root)):
        raise ValueError("Expected a physical WPF workspace")
    inputs = win._receipt(root / "inputs.json")
    machine = win.MACHINE[inputs["platform"]][0]
    source = root / "source-candidate" / CAPTURE
    bridge = root / win.BRIDGE
    if (not _offline(os.environ) or not win._clean_desktop() or win._sha(win._plain(bridge)) != inputs["bridge"]
            or _tree(root / "offline") != FEED or any(_tree(root / ("source-" + role)) != inputs[role] for role in ROLES)):
        raise ValueError("Unverified input or desktop")
    _, sdk = _tools()
    if (str(sdk.parent) != os.environ.get("DOTNET_ROOT") or win._sha(sdk) != inputs["dotnetHost"]
            or win._machine(sdk) != machine):
        raise ValueError("Unexpected SDK host")
    driver = runpy.run_path(str(source / "source_pair.py"))
    with ThreadPoolExecutor(max_workers=2) as pool:
        jobs = [pool.submit(driver["prepare"], root / ("source-" + role), root / role,
                            bridge if role == "candidate" else None, local=True) for role in ROLES]
        for job in jobs:
            job.result()
    subprocess.run([sdk, "build", str(source / "CodeRim.WindowCapture.csproj"),
                    "-c", "Release", "-o", str(root / "probe"), "--disable-build-servers"],
                   check=True, timeout=300)
    probe = root / "probe/CodeRim.WindowCapture.dll"
    if (not win._plain(probe).is_file() or (root / "release/app" / win.BRIDGE).exists()
            or win._sha(win._plain(root / "candidate/app" / win.BRIDGE)) != inputs["bridge"]
            or any(win._machine(win._plain(root / role / "app/CodeRim.exe")) != machine for role in ROLES)
            or not _offline(os.environ) or not win._clean_desktop()):
        raise ValueError("Wrong application, bridge or session")
    trees = {key: _tree(root / key) for key in BUILT}
    (root / "built.json").write_text(json.dumps(trees))
    driver["exercise"](root, probe, root / "capture/pairs.json", local=True)
    if (not _offline(os.environ) or not win._clean_desktop()
            or any(_tree(root / k) != digest for k, digest in trees.items())):
        raise ValueError("Fixture changed during comparison")
    captures = root / "capture"
    result = win._receipt(captures / "pairs.json")
    if list(result["views"]) != list(driver["VIEWS"]):
        raise ValueError("Missing or reordered source views")
    (root / "complete.json").write_text(json.dumps({"capture": _tree(captures), "built": _tree_digest(trees)}))


def _complete(receipt):
    views = receipt.get("views", {})
    return (isinstance(views, dict) and len(views) == 25 and receipt.get("accountMetricsEqual") is True
            and not any(receipt.get("fixtureErrors", {"missing": True}).values())
            and all(row[side].get("fullClient") is True for row in (receipt, *views.values()) for side in ROLES)
            and all(row.get(k) is True for row in (receipt, *views.values())
                    for k in ("sameMappedClient", "physicalPixelsCompared", "physicalPixelsEqual",
                              "compositorPixelsEqual", "bothBlendChecksExact")))


def _export(captures, receipt, out):
    end = "windows-analytics-session-list-end"
    expected = {}
    for side in ROLES:
        for view in (end, "session-detail-dense", "windows-analytics-dense-timeline",
                     "connection-clawrouter", "connection-openrouter", "windows-analytics-session-list-wide"):
            frame = receipt["views"][view][side]
            path = Path(end, "wide-" + side + ".png") if view.endswith("-wide") else Path(view, side + ".png")
            expected[path] = (frame["Width"], frame["Height"])
    if {f.relative_to(captures) for f in captures.glob("*/*.png")} != expected.keys():
        raise ValueError("Incomplete window captures")
    checked = {path: win._png(captures / path, size) for path, size in expected.items()}
    for path, digest in checked.items():
        target = out / path
        target.parent.mkdir(exist_ok=True)
        win._plain(target.parent)
        with win._plain(captures / path).open("rb") as src, target.open("xb") as dst:
            shutil.copyfileobj(src, dst)
        if win._sha(target) != digest:
            raise ValueError("Window capture changed")


def run(args, checkout, root, bridge, expected, report, out):
    rows = report["checks"]
    revision, feed = args.wpf_only
    machine = win.MACHINE[args.platform][0]
    git, sdk = _tools()
    if (not _local_session() or not git or not sdk or revision == win.PUBLIC
            or not all(_fixed(path) for path in (checkout, feed, out, root.parent))
            or win._machine(sdk) != machine):
        rows.append(win._row(NAME, "BLOCKED", "Require Git, native .NET 10 and a dedicated non-admin local Windows 11 session."))
        return
    root.mkdir()
    env = win._environment(root / "home")
    if not _offline(env):
        rows.append(win._row(NAME, "BLOCKED", "Use a standard user and disconnect network interfaces on the disposable machine."))
        return
    _configure(root, sdk, feed, env)
    version = subprocess.check_output([sdk, "--version"], env=env, cwd=root, timeout=30,
                                      stderr=subprocess.DEVNULL).decode().strip()
    if not re.fullmatch(r"10\.0\.\d+", version):
        raise ValueError("Require .NET 10")
    inputs = dict(platform=args.platform, referenceRevision=win.PUBLIC, candidateRevision=revision,
                  bridge=expected, feed=FEED, sdk=version, dotnetHost=win._sha(sdk), git=win._sha(git),
                  verifier=win._sha(Path(__file__)))
    for role, commit in zip(ROLES, (win.PUBLIC, revision)):
        inputs[role] = _snapshot(git, checkout, commit, root / ("source-" + role), env)
    shutil.copyfile(win._plain(bridge), root / win.BRIDGE)
    report["wpfInputs"] = inputs
    (root / "inputs.json").write_text(json.dumps(inputs))
    captures = root / "capture"
    captures.mkdir()
    # Each build, handshake and probe has its own timeout. Let the driver's
    # finally block reap the owned app process on failure.
    proc = subprocess.run([sys.executable, "-IB", str(Path(__file__).resolve())], cwd=root, env=env,
                          stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    if not (root / "built.json").exists():
        rows.append(win._row(NAME, "FAIL", "Offline build or input validation failed. Check the SDK and local feed."))
        return
    trees = win._receipt(root / "built.json")
    if set(trees) != set(BUILT) or not all(re.fullmatch("[0-9a-f]{64}", digest) for digest in trees.values()):
        raise ValueError("Incomplete build receipt")
    report["wpfBuild"] = trees
    path = captures / "pairs.json"
    complete = False
    if path.is_file():
        receipt = win._receipt(path)
        # Per-process identity was checked while each process was alive.
        for row in [receipt, *receipt.get("views", {}).values()]:
            for role in ROLES:
                row.get(role, {}).get("fixtureProcess", {}).pop("pid", None)
        with (out / "pairs.json").open("x", encoding="utf-8") as fp:
            json.dump(receipt, fp, allow_nan=False, indent=2)
        complete = _complete(receipt)
    if proc.returncode == 0 and complete:
        if win._receipt(root / "complete.json") != {"capture": _tree(captures), "built": _tree_digest(trees)}:
            raise ValueError("Comparison output changed")
        _export(captures, receipt, out)
        rows.append(win._row(NAME, "PASS", "All 26 controlled source pairs and the original checks completed."))
    else:
        rows.append(win._row(NAME, "FAIL", "Missing or different source frames or failed fixture. Review pairs.json if present."))


if __name__ == "__main__":
    _build_and_compare()

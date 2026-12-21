"""Opt-in checks for trusted, unpacked Windows release pairs on a disposable desktop."""

import ctypes
from ctypes import wintypes as wt
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import stat
import struct
import subprocess
import sys
import tempfile
import time
import zlib

MACHINE = {"windows-x64": (0x8664, "X64"), "windows-arm64": (0xAA64, "Arm64")}
PUBLIC = "14c332b30fd35cd266b40a4f9384b4b065b63707"
# v2.1.41 ZIPs. Hash the sorted JSON map of relative paths to file SHA-256s,
# not directory timestamps or archive compression. The public bootstrap omits the CLI.
PUBLIC_INVENTORIES = {
    "X64": "72037f217ce1b0e954096170d082f02df4ab72265e673554ebd37eeaa39923da",
    "Arm64": "6a782091f3c39a01588b91942c572c02410843853077d02512107e47b897e43f",
}
TRAY_NAME = "Explorer tray lifecycle (source probe)"
BRIDGE = "coderim_accounting_bridge.dll"
WORKER = "CodeRim.UpdateWorker.exe"
BOOTSTRAP = "CodeRim.bootstrap.json"
PINS = {"guiSha256": "CodeRim.exe", "cliSha256": "CodeRimCLI.exe", "workerSha256": WORKER,
        "hostSha256": "CodeRimCLIHost.exe", "bridgeSha256": BRIDGE}
RENDERS = (
    "dashboard", "tray-light", "tray-dark",
    *(f"tray-mark-{size}" for size in (16, 20, 24, 32, 48)),
    *(f"{page}-{theme}-min" for page in ("general", "usage", "providers", "notch")
      for theme in ("dark", "light", "high-contrast")),
)
DESKTOP = (
    "account-history-overview",
    *(f"notch-shell-{edge}" for edge in ("Left", "Right", "Top", "Bottom")),
    *(f"settings-frame-{case}" for case in ("default", "offscreen", "oversized", "restored", "caption-restored")),
)
RECEIPTS = ("native-host", "ui-checks", "tray-reference", "settings-reference")


def plan(args, root):
    if getattr(args, "wpf_only", None):
        return [
            f"Use a disposable Windows 11 {MACHINE[args.platform][1]} physical console, native Python, Git and .NET 10.",
            "Use a fresh non-admin account, disconnect all network interfaces and keep Explorer unobstructed.",
            "Supply --isolated-desktop, complete public and candidate packages and --repo with both reviewed commits.",
            "Use --wpf-only COMMIT FEED for the candidate HEAD and the pinned offline NuGet package directory.",
            "Compare 26 synthetic source pairs including full physical pixels, composition and process measurements.",
            "This separate check leaves package smoke, tray, installation, input and hosted results open.",
        ]
    return [
        f"Use native Python 3.11+ on an unlocked, disposable Windows 11 {MACHINE[args.platform][1]} desktop.",
        "Use trusted complete unpacked packages (folder or CodeRim.exe), no personal apps, data or accounts.",
        "Use the full public 2.1.41 ZIP and the original candidate bootstrap or embedded worker inventory. Verify publisher and build source separately.",
        "Smoke changes and restores HKCU startup registration and may capture the visible desktop. Keep it unobstructed.",
        "Run isolated copies with --smoke-test --capture. Compare routed commands, WPF and tray PNGs.",
        "Record desktop verification separately, plus smoke CPU, peak working set and time to first visible HWND.",
        "Supply --reference-source (public checkout) and native .NET 10 SDK for the Explorer tray lifecycle probe.",
        "Use clean, separate Git checkouts, with the public one at 14c332b3. Keep output outside both.",
        "Use the kit's pinned packages folder or set CODERIM_TRAY_FEED to its absolute local path.",
        "Use --wpf-only COMMIT FEED separately for the 26 physical source pairs. Keep hosted results separate.",
        "No installer, update, ordinary launch or physical input. Review measurements and missing checks separately.",
    ]


def _row(name, status, detail):
    return dict(name=name, status=status, detail=detail)


def _sha(path):
    with path.open("rb") as file:
        return hashlib.file_digest(file, "sha256").hexdigest()


def _machine(path):
    with path.open("rb") as file:
        header = file.read(64)
        if len(header) == 64 and header.startswith(b"MZ"):
            file.seek(int.from_bytes(header[60:], "little"))
            pe = file.read(6)
            if len(pe) == 6 and pe[:4] == b"PE\0\0":
                return int.from_bytes(pe[4:], "little")
    return None


def _file_version(path):
    version = ctypes.windll.version
    size = version.GetFileVersionInfoSizeW(str(path), None)
    if size <= 0:
        return None
    buffer = ctypes.create_string_buffer(size)
    fixed = ctypes.POINTER(wt.DWORD)()
    count = wt.UINT()
    if (not version.GetFileVersionInfoW(str(path), 0, size, buffer)
            or not version.VerQueryValueW(buffer, "\\", ctypes.byref(fixed), ctypes.byref(count))
            or count.value < 52 or not fixed or fixed[0] != 0xFEEF04BD):
        return None
    return (fixed[2] >> 16, fixed[2] & 65535, fixed[3] >> 16, fixed[3] & 65535)


def _plain(path):
    info = path.lstat()
    if (stat.S_ISLNK(info.st_mode) or getattr(info, "st_file_attributes", 0) & stat.FILE_ATTRIBUTE_REPARSE_POINT
            or not (stat.S_ISDIR(info.st_mode) or stat.S_ISREG(info.st_mode))):
        raise ValueError("Unsupported linked or special input")
    return path


def _package(source, dest, machine, candidate):
    _plain(source)
    if source.is_file():
        if source.name.lower() != "coderim.exe":
            raise ValueError("Expected CodeRim.exe")
        source = source.parent
    for name in ("CodeRim.exe", "CodeRimCLI.exe", WORKER, *((BRIDGE,) if candidate else ())):
        if _machine(_plain(source / name)) != machine:
            raise ValueError("Invalid or wrong-architecture package")
    if dest.is_relative_to(source) or (source / ".coderim-install.json").exists():
        raise ValueError("Use an unpacked release in a separate directory")
    # A dedicated package directory only. Never walk the desktop, logs or profile.
    dest.mkdir()
    files = {}
    for path in source.iterdir():
        if path.name not in ("bin", "ThirdParty", "CodeRim.exe", "CodeRim.UpdateWorker.exe",
                              "CodeRimCLI.exe", "CodeRimCLIHost.exe", "CodeRim.bootstrap.json",
                              "LICENSE.txt", "NOTICE.txt", "README.md", "Rust-CLI-Notices.txt", "Rust-Notices.txt",
                              "install.ps1", "connect-claude.ps1") and path.suffix.lower() not in (".dll", ".pdb"):
            raise ValueError("Unexpected entry in release directory")
        _plain(path)
        if path.is_dir():
            if path.name not in ("bin", "ThirdParty"):
                raise ValueError("Unexpected package directory")
            for child in path.rglob("*"):
                _plain(child)
            shutil.copytree(path, dest / path.name)
        else:
            shutil.copyfile(path, dest / path.name)
    for path in sorted(dest.rglob("*")):
        if path.is_file():
            files[path.relative_to(dest).as_posix()] = _sha(path)
    return files


def _reference_inventory(files, arch):
    raw = json.dumps(files, sort_keys=True, separators=(",", ":")).encode("ascii")
    return hashlib.sha256(raw).hexdigest() == PUBLIC_INVENTORIES[arch]


def _worker_inventory(worker):
    """Read the Required ZIP worker's neutral RT_RCDATA 21001 without loading or running it.

    Mirror SignedInstallPayload.ReadResource bounds. Authenticode trust requires separate verification.
    """
    length = worker.stat().st_size
    with worker.open("rb") as stream:
        def read(offset, size):
            if offset < 0 or offset + size > length:
                raise ValueError("Truncated worker")
            stream.seek(offset)
            data = stream.read(size)
            if len(data) != size:
                raise ValueError("Short read")
            return data

        # _machine already checked the DOS and PE signatures and target architecture.
        pe, = struct.unpack("<I", read(60, 4))
        sections, optional_size = struct.unpack("<H12xH", read(pe + 6, 16))
        optional = read(pe + 24, optional_size)
        if (not 1 <= sections <= 96 or optional[:2] != b"\x0b\x02"
                or struct.unpack_from("<I", optional, 108)[0] < 5):
            raise ValueError("Invalid PE32+ worker")
        tree_rva, tree_size = struct.unpack_from("<II", optional, 112 + 2 * 8)
        cert, cert_size = struct.unpack_from("<ii", optional, 112 + 4 * 8)
        if cert <= 0 or cert_size < 8 or cert + cert_size > length or not 16 <= tree_size <= 4 * 1024**2:
            raise ValueError("Missing certificate table or resources")
        table = read(pe + 24 + optional_size, sections * 40)

        def read_rva(rva, size):
            # SignedInstallPayload rejects manifest RVAs outside the signed PE reader's range.
            if rva > 0x7fffffff:
                raise ValueError("Worker resource RVA exceeds Int32")
            offsets = [raw + rva - start for start, span, raw in struct.iter_unpack("<12xiii16x", table)
                       if 0 <= start <= rva and rva + size <= start + span]
            if len(offsets) != 1 or (offsets[0] < cert + cert_size and offsets[0] + size > cert):
                raise ValueError("Invalid worker resource location")
            return read(offsets[0], size)

        tree = read_rva(tree_rva, tree_size)
        offset = 0
        for key, directory in ((10, True), (21001, True), (0, False)):
            count = sum(struct.unpack_from("<HH", tree, offset + 12))
            if count > 512 or offset + 16 + 8 * count > len(tree):
                raise ValueError("Invalid worker resource directory")
            entries = tree[offset + 16:offset + 16 + 8 * count]
            hits = [target for tag, target in struct.iter_unpack("<II", entries) if tag == key]
            if len(hits) != 1 or bool(hits[0] >> 31) != directory:
                raise ValueError("Missing or ambiguous worker inventory")
            offset = hits[0] & 0x7fffffff
        rva, size = struct.unpack_from("<II8x", tree, offset)
        if not 1 <= size <= 1024**2:
            raise ValueError("Invalid worker inventory size")
        return read_rva(rva, size)


def _candidate_inventory(package, files, machine, arch):
    """Check copied files against the package's own inventory before either smoke starts."""
    for name in PINS.values():
        if name not in files or _machine(_plain(package / name)) != machine:
            raise ValueError("Incomplete or mixed-architecture candidate")
    version = _file_version(package / "CodeRim.exe")
    if not version or version[3] != 0:
        raise ValueError("Missing candidate version")
    for name in ("CodeRimCLI.exe", "CodeRimCLIHost.exe"):
        if _file_version(package / name) != version:
            raise ValueError("Mismatched candidate version")
    release = ".".join(map(str, version[:3]))
    if BOOTSTRAP in files:
        # Match package-installer.ps1. Never fall back if a supplied bootstrap is invalid.
        def unique(pairs):
            obj = dict(pairs)
            if len(obj) != len(pairs):
                raise ValueError("Duplicate bootstrap field")
            return obj

        with (package / BOOTSTRAP).open("rb") as stream:
            raw = stream.read(4097)
        if len(raw) > 4096 or _file_version(package / WORKER) != version:
            raise ValueError("Invalid bootstrap or worker version")
        pins = json.loads(raw.decode("utf-8"), object_pairs_hook=unique)
        declared = pins.get("version") if isinstance(pins, dict) else None
        if (not isinstance(declared, str) or not re.fullmatch(re.escape(release) + r"(?:[.-][0-9A-Za-z.-]+)?", declared)
                or pins != {"version": declared, **{key: files[name] for key, name in PINS.items()}}):
            raise ValueError("Stale or invalid candidate bootstrap")
        return "Bootstrap SHA-256 matches the GUI, CLI, companion host, update worker and Rust DLL."

    # Required mode embeds update_payload_manifest.py's canonical inventory before signing the worker.
    # Generate it from local names only. Never interpret any embedded path as a filesystem path.
    inventory = [{"path": name, "size": (package / name).stat().st_size, "sha256": files[name]}
                 for name in sorted(files) if name != WORKER]
    expected = dict(schema=1, product="CodeRim", version=release, architecture=arch.lower(), files=inventory)
    if _worker_inventory(package / WORKER) != json.dumps(expected, separators=(",", ":")).encode("utf-8"):
        raise ValueError("Mismatched worker inventory")
    return "Embedded inventory matches the staged payload excluding the update worker itself."


def _environment(home):
    env = {name: os.environ[name] for name in (
        "SystemRoot", "WINDIR", "SystemDrive", "ComSpec", "ProgramFiles", "ProgramFiles(x86)",
        "ProgramData", "PROCESSOR_ARCHITECTURE", "NUMBER_OF_PROCESSORS", "PATHEXT"
    ) if name in os.environ}
    system = Path(env["SystemRoot"]) / "System32"
    env["PATH"] = os.pathsep.join(map(str, (system, system.parent, system / "WindowsPowerShell/v1.0")))
    for name, sub in (("TEMP", "tmp"), ("TMP", "tmp"), ("APPDATA", "roaming"), ("LOCALAPPDATA", "local"),
                      ("CODEX_HOME", "codex"), ("CLAUDE_CONFIG_DIR", "claude"), ("CODERIM_DATA_DIR", "data"),
                      ("DOTNET_BUNDLE_EXTRACT_BASE_DIR", "bundle"), ("DOTNET_CLI_HOME", "sdk")):
        (home / sub).mkdir(parents=True, exist_ok=True)
        env[name] = str(home / sub)
    env.update(HOME=str(home), USERPROFILE=str(home), DOTNET_CLI_TELEMETRY_OPTOUT="1")
    return env


def _clean_desktop():
    import winreg
    ui = ctypes.windll.user32
    ui.FindWindowW.restype = wt.HWND
    ui.OpenInputDesktop.restype = wt.HANDLE
    handle = ui.OpenInputDesktop(0, False, 0x0100)
    if not handle:
        return False
    ui.CloseDesktop(wt.HANDLE(handle))
    if not ui.FindWindowW("Shell_TrayWnd", None):
        return False
    for suffix in ("Run", r"Explorer\StartupApproved\Run"):
        try:
            with winreg.OpenKey(winreg.HKEY_CURRENT_USER, "Software\\Microsoft\\Windows\\CurrentVersion\\" + suffix) as key:
                # A null data buffer queries existence without retrieving the user's command.
                status = ctypes.windll.advapi32.RegQueryValueExW(wt.HANDLE(int(key)), "CodeRim", None, None, None, None)
                if status != 2:  # ERROR_FILE_NOT_FOUND
                    return False
        except FileNotFoundError:
            pass
    return True


def _visible(pid):
    ui = ctypes.windll.user32
    found = False

    @ctypes.WINFUNCTYPE(wt.BOOL, wt.HWND, wt.LPARAM)
    def inspect(hwnd, unused):
        nonlocal found
        owner = wt.DWORD()
        ui.GetWindowThreadProcessId(wt.HWND(hwnd), ctypes.byref(owner))
        rect = wt.RECT()
        if (owner.value == pid and ui.IsWindowVisible(wt.HWND(hwnd))
                and ui.GetClientRect(wt.HWND(hwnd), ctypes.byref(rect)) and rect.right > 0 and rect.bottom > 0):
            found = True
            return False
        return True

    ui.EnumWindows(inspect, 0)
    return found


def _peak(handle):
    class Counters(ctypes.Structure):
        _fields_ = [("cb", wt.DWORD), ("faults", wt.DWORD), ("peak", ctypes.c_size_t),
                    ("remaining", ctypes.c_size_t * 7)]

    mem = Counters(cb=ctypes.sizeof(Counters))
    if ctypes.windll.psapi.GetProcessMemoryInfo(wt.HANDLE(int(handle)), ctypes.byref(mem), mem.cb):
        return mem.peak
    return 0


def _cpu_ms(handle):
    times = [ctypes.c_uint64() for _ in range(4)]
    if not ctypes.windll.kernel32.GetProcessTimes(wt.HANDLE(int(handle)), *(ctypes.byref(t) for t in times)):
        return None
    return (times[2].value + times[3].value) / 10_000


def _smoke(package, work, captures):
    env = _environment(work)
    captures.mkdir()
    start = time.perf_counter()
    first = None
    peak = 0
    command = [package / "CodeRim.exe", "--smoke-test", "--capture", captures / "windows-dashboard.png"]
    with subprocess.Popen(command, cwd=work, env=env, stdin=subprocess.DEVNULL,
                          stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL) as proc:
        try:
            while proc.poll() is None:
                elapsed = time.perf_counter() - start
                if elapsed >= 180:
                    raise subprocess.TimeoutExpired("NativeSmoke", 180)
                peak = max(peak, _peak(proc._handle))
                if first is None and _visible(proc.pid):
                    first = round((time.perf_counter() - start) * 1000, 2)
                time.sleep(0.02)
            result = dict(exit_code=proc.returncode, first_visible_hwnd_ms=first,
                          elapsed_ms=round((time.perf_counter() - start) * 1000, 2))
            result.update(cpu_ms=_cpu_ms(proc._handle), peak_working_set_bytes=peak)
            return result
        finally:
            if proc.poll() is None:
                proc.kill()  # Only the still-owned, temporary smoke child.
                proc.wait()


def _receipt(path):
    data = json.loads(_plain(path).read_bytes())
    if not isinstance(data, dict):
        raise ValueError("Invalid receipt")
    return data


def _png(path, expected_size=None):
    # Compare file bytes as before. A valid outer CRC alone does not show that
    # the smoke encoder produced even one complete row. Check the single,
    # non-interlaced 8-bit stream without retaining or converting any pixels.
    digest = hashlib.sha256()
    decoder = zlib.decompressobj()
    decoded = 0
    with _plain(path).open("rb") as stream:
        def read(size):
            data = stream.read(size)
            if len(data) != size:
                raise ValueError("Incomplete PNG")
            digest.update(data)
            return data

        def pixels(data):
            nonlocal decoded
            while data:
                try:
                    block = decoder.decompress(data, min(65536, total - decoded + 1))
                except zlib.error as error:
                    raise ValueError("Corrupt PNG compression") from error
                if decoder.unused_data or decoded + len(block) > total:
                    raise ValueError("Excess PNG data")
                if any(filter_type > 4 for filter_type in block[(-decoded) % stride::stride]):
                    raise ValueError("Invalid PNG filter")
                decoded += len(block)
                data = decoder.unconsumed_tail

        if read(8) != b"\x89PNG\r\n\x1a\n":
            raise ValueError("Invalid PNG")
        header = started = False
        metadata = {}
        while True:
            length, kind = struct.unpack(">I4s", read(8))
            if length > 0x7fffffff or (not header and kind != b"IHDR") or (kind == b"IEND" and length):
                raise ValueError("Invalid PNG chunk")
            checksum = zlib.crc32(kind)
            if kind == b"IHDR":
                if header or length != 13:
                    raise ValueError("Invalid PNG header")
                info = read(13)
                width, height, depth, color, compression, filtering, interlace = struct.unpack(">IIBBBBB", info)
                channels = {0: 1, 2: 3, 4: 2, 6: 4}.get(color)
                if not channels or depth != 8 or compression or filtering or interlace:
                    raise ValueError("Unsupported smoke PNG encoding")
                if not width or not height or width * height > 64 * 1024 * 1024:
                    raise ValueError("Invalid PNG dimensions")
                if expected_size is not None and (width, height) != expected_size:
                    raise ValueError("Mismatched PNG dimensions")
                stride = width * channels + 1
                total = height * stride
                checksum = zlib.crc32(info, checksum)
                length = 0
                header = True
            elif kind == b"IDAT":
                started = True
            elif kind != b"IEND":
                # Only the declarations produced by the smoke encoders are
                # supported. Never silently skip transparency or animation.
                sizes = {b"sRGB": 1, b"gAMA": 4, b"pHYs": 9}
                if started or kind in metadata or length != sizes.get(kind):
                    raise ValueError("Unsupported smoke PNG metadata")
                payload = read(length)
                metadata[kind] = payload
                # PNG 3, four-byte unsigned integers and table 17 (sRGB).
                # https://www.w3.org/TR/png-3/
                if ((kind == b"sRGB" and payload[0] > 3)
                        or (kind == b"gAMA" and (payload[0] >= 128 or not any(payload)))
                        or (kind == b"pHYs" and (payload[0] >= 128 or payload[4] >= 128 or payload[8] > 1))
                        or (b"sRGB" in metadata and b"gAMA" in metadata
                            and int.from_bytes(metadata[b"gAMA"], "big") != 45455)):
                    raise ValueError("Invalid smoke PNG metadata")
                checksum = zlib.crc32(payload, checksum)
                length = 0
            while length:
                part = read(min(length, 65536))
                checksum = zlib.crc32(part, checksum)
                if kind == b"IDAT":
                    pixels(part)
                length -= len(part)
            if checksum != int.from_bytes(read(4), "big"):
                raise ValueError("Corrupt PNG chunk")
            if kind == b"IEND":
                if not decoder.eof or decoded != total or stream.read(1):
                    raise ValueError("Invalid PNG end")
                return digest.hexdigest()


def _rect(value):
    if isinstance(value, dict):
        rect = tuple(value.get(k) for k in ("X", "Y", "Width", "Height"))
        if all(type(v) is int for v in rect) and rect[2] > 0 and rect[3] > 0:
            return rect
    return None


def _verified_client(data):
    # The native recorder checks only the visible intersection. WPF's requested
    # rectangle can include chrome or rounding and is not the client rectangle.
    client = _rect(data.get("nativeClient"))
    screen = _rect(data.get("virtualScreen"))
    attempts = data.get("attempts")
    if (data.get("captureStatus") != "verified" or data.get("screenPixelsVerified") is not True
            or not client or not screen or _rect(data.get("captured")) != client
            or not isinstance(attempts, list) or not attempts or not isinstance(attempts[-1], dict)):
        return None
    x, y, width, height = client
    sx, sy, sw, sh = screen
    last = attempts[-1]
    if (sx <= x and sy <= y and x + width <= sx + sw and y + height <= sy + sh
            and data.get("samplePoints") == data.get("ownedSamplePoints") == 9
            and last.get("OwnedBefore") == last.get("OwnedAfter") == 9
            and last.get("Status") == "verified" and last.get("HasDrawing") is True
            and type(last.get("DifferentPixels")) is int and last["DifferentPixels"] == 0
            and not last.get("OwnershipMisses")):
        return width, height
    return None


def _inspect(src, dest, arch, candidate):
    dest.mkdir()
    checks, renders, desktop = {}, {}, {}
    for name in RECEIPTS:
        path = src / f"windows-{name}.json"
        receipt = _receipt(path)
        if name == "native-host":
            if any(receipt.get(k) != arch for k in ("os_architecture", "process_architecture")):
                raise ValueError("Emulated or wrong host")
        else:
            values = receipt["checks"]
            if not isinstance(values, list) or not values or not all(isinstance(s, str) and s for s in values):
                raise ValueError("Missing smoke checks")
            if name == "ui-checks":
                if "Usage window renders" not in values:
                    raise ValueError("No dashboard render")
            elif receipt.get("completed") is not True:
                raise ValueError("Incomplete fixture")
            checks[name] = values
        shutil.copyfile(path, dest / path.name)
    for name in RENDERS:
        path = src / f"windows-{name}.png"
        renders[name] = _png(path)
        shutil.copyfile(path, dest / path.name)
    # Public captures can include other windows. Keep only owner-verified candidate pixels.
    if candidate:
        for name in DESKTOP:
            path = src / f"windows-{name}.screen.png"
            meta = path.with_name(path.name + ".capture.json")
            data = _receipt(meta)
            shutil.copyfile(meta, dest / meta.name)
            size = _verified_client(data)
            desktop[name] = size is not None
            if size:
                _png(path, size)
                shutil.copyfile(path, dest / path.name)
    return checks, renders, desktop


def _window_renders(src, dest, candidate):
    # The WPF renderer and PrintWindow draw the fixture itself. Neither proves
    # that the client was visible. Never retain the public desktop bitmap.
    renders = {}
    for name in DESKTOP:
        wpf = src / f"windows-{name}.png"
        renders[name] = _png(wpf)
        shutil.copyfile(wpf, dest / wpf.name)
        if candidate:
            receipt = _receipt(dest / f"windows-{name}.screen.png.capture.json")
            if any(attempt.get("HasDrawing") is True for attempt in receipt["attempts"]):
                # The HWND image can be clipped and uses device pixels, unlike WPF.
                owned = src / f"windows-{name}.screen.hwnd.png"
                _png(owned)
                shutil.copyfile(owned, dest / owned.name)
    return renders


def _revision(git, source, env):
    def read(*options):
        return subprocess.check_output(
            [git, "--no-optional-locks", "-c", "core.fsmonitor=false", "-C", source, *options],
            env=env, stdin=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=30,
        ).strip()

    if read("rev-parse", "--show-prefix") or read("status", "--porcelain=v1", "-z", "--untracked-files=normal"):
        return None
    return read("rev-parse", "--verify", "HEAD").decode("ascii")


def tray_feed():
    return Path(os.environ.get("CODERIM_TRAY_FEED", Path(__file__).resolve().parents[3] / "packages"))


def _tray(args, root, bridge, work, out, machine):
    name = TRAY_NAME
    source = args.reference_source
    tool = root / "Scripts/rust_migration/windows-tray-menu/check.py"
    dotnet, git = shutil.which("dotnet"), shutil.which("git")
    if (not source or not (source / "Windows/src/CodeRim.Windows/CodeRim.Windows.csproj").is_file()
            or source.samefile(root) or not tool.is_file() or not dotnet or not git or _machine(Path(dotnet)) != machine):
        return _row(name, "BLOCKED", "Supply a distinct public --reference-source checkout, Git and native .NET 10 SDK.")
    env = _environment(work)
    try:
        reference, candidate = (_revision(git, src, env) for src in (source, root))
    except subprocess.SubprocessError:
        return _row(name, "BLOCKED", "Unable to verify the requested Git revisions.")
    if reference != PUBLIC or not candidate or candidate == PUBLIC:
        return _row(name, "BLOCKED", "Require clean public 14c332b3 and candidate Git checkouts.")
    sdk = subprocess.run([dotnet, "--list-sdks"], cwd=work, env=env, stdin=subprocess.DEVNULL,
                         capture_output=True, timeout=30)
    if sdk.returncode or not any(line.startswith(b"10.") for line in sdk.stdout.splitlines()):
        return _row(name, "BLOCKED", "Native .NET 10 SDK missing.")
    # The probe builds both checkouts in the disposable profile. Use the same
    # verified, private restore source as the offline WPF comparison.
    import windows_pair
    feed = getattr(args, "tray_feed", None) or tray_feed()
    try:
        if not windows_pair._fixed(feed):
            raise ValueError("Expected a local feed")
        windows_pair._configure(work, Path(dotnet), feed, env)
        env.pop("CODERIM_ISOLATED_WPF_ROOT")
    except (OSError, ValueError):
        return _row(name, "FAIL", "Supply the complete pinned packages folder on a local fixed disk.")
    report = out / "tray.json"
    run = subprocess.run([sys.executable, "-IB", tool, "--reference-source", source.resolve(),
                          "--library", bridge, "--output", report], cwd=work, env=env,
                         stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    data = _receipt(report)
    complete = run.returncode == 0 and data.get("completed") is True and data.get("stage") == "complete"
    for key in ("samples", "shell", "createAfterHistory"):
        for side in ("public", "rust"):
            entries = data.get(key, {}).get(side)
            complete &= isinstance(entries, list) and len(entries) == 5
    return _row(name, "PASS" if complete else "FAIL", f"Helper exit {run.returncode}. Public {reference}, candidate {candidate}. "
                f"Offline feed {windows_pair.FEED}. See tray.json.")


def run(args, root, out):
    physical = bool(getattr(args, "wpf_only", None))
    rows = [] if physical else [_row("26 display pairs", "BLOCKED",
                                     "Use --wpf-only COMMIT FEED in a separate, disconnected test session.")]
    report = {"checks": rows, "measurements": {}, "inputSHA256": {}}
    if (sys.platform != "win32" or not args.isolated_desktop or sys.getwindowsversion().build < 22000
            or not _clean_desktop()):
        rows.append(_row("desktop", "BLOCKED", "Requires an empty disposable Windows 11 profile and interactive Explorer."))
        return report
    machine, arch = MACHINE[args.platform]
    pairs = {}
    with tempfile.TemporaryDirectory(prefix="cr-check-", dir=args.wpf_temp if physical else None) as temp:
        base = Path(temp).resolve() if physical else Path(temp)
        for side in ("reference", "candidate"):
            try:
                report["inputSHA256"][side] = _package(getattr(args, side), base / side, machine, side == "candidate")
            except (OSError, ValueError) as error:
                rows.append(_row(side, "BLOCKED", f"Check complete unpacked {arch} package ({type(error).__name__})."))
                return report
        public, candidate = report["inputSHA256"]["reference"], report["inputSHA256"]["candidate"]
        if (public["CodeRim.exe"] == candidate["CodeRim.exe"] or (base / "reference" / BRIDGE).exists()
                or _file_version(base / "reference/CodeRim.exe") != (2, 1, 41, 0)):
            rows.append(_row("packages", "BLOCKED", "Require a public 2.1.41 release without a bridge and a distinct candidate GUI."))
            return report
        if not _reference_inventory(public, arch):
            rows.append(_row("reference inventory", "BLOCKED", "Unpack the complete original 2.1.41 ZIP for this architecture."))
            return report
        rows.append(_row("reference inventory", "PASS", "Every staged file matches the public 2.1.41 ZIP."))
        try:
            detail = _candidate_inventory(base / "candidate", candidate, machine, arch)
        except (OSError, ValueError, RecursionError, struct.error):
            rows.append(_row("candidate inventory", "BLOCKED",
                             "Missing or inconsistent candidate files, versions, bootstrap or embedded worker inventory."))
            return report
        rows.append(_row("candidate inventory", "PASS", detail))
        rows.append(_row("build provenance", "UNVERIFIED",
                         "Verify publisher, candidate release hashes and package-to-source identity separately."))
        if physical:
            import windows_pair
            try:
                windows_pair.run(args, root, base / "source-only", base / "candidate" / BRIDGE,
                                 candidate[BRIDGE], report, out)
            except (OSError, ValueError, TypeError, AttributeError, KeyError, RecursionError,
                    RuntimeError, subprocess.SubprocessError) as error:
                rows.append(_row(windows_pair.NAME, "FAIL", f"Incomplete comparison ({type(error).__name__})."))
            rows.append(_row("release scope", "UNVERIFIED",
                             "Package smoke, tray, hosted parity, physical input, startup and install tests are separate."))
            return report
        window_renders = {}
        for side in ("reference", "candidate"):
            captures = base / (side + "-captures")
            try:
                metrics = _smoke(base / side, base / (side + "-home"), captures)
                report["measurements"][side] = metrics
                if metrics["exit_code"] != 0:
                    raise ValueError("Native failure")
                pairs[side] = _inspect(captures, out / side, arch, side == "candidate")
                rows.append(_row(side, "PASS", "Native synthetic smoke and required receipts completed."))
                absent = [k for k in ("cpu_ms", "peak_working_set_bytes", "first_visible_hwnd_ms") if not metrics[k]]
                rows.append(_row(side + " metrics", "FAIL" if absent else "PASS",
                                 ("Missing " + ", ".join(absent)) if absent else
                                 "One smoke process. Peak working set and first visible HWND polled at 20 ms."))
            except (OSError, ValueError, KeyError, TypeError, subprocess.TimeoutExpired) as error:
                progress = captures / "windows-ui-progress.json"
                if progress.exists():
                    shutil.copyfile(_plain(progress), out / (side + "-progress.json"))
                rows.append(_row(side, "FAIL", f"Native smoke or required evidence failed ({type(error).__name__})."))
            if side in pairs:
                try:
                    window_renders[side] = _window_renders(captures, out / side, side == "candidate")
                except (OSError, ValueError, KeyError, TypeError, AttributeError) as error:
                    rows.append(_row(side + " window renders", "FAIL",
                                     f"Incomplete WPF or PrintWindow evidence ({type(error).__name__})."))
            if not _clean_desktop():
                rows.append(_row("desktop recovery", "FAIL", "Desktop unavailable or startup registration remains. Discard this profile."))
                return report
        if len(pairs) == 2:
            left, right = pairs["reference"], pairs["candidate"]
            for name in ("tray-reference", "settings-reference"):
                rows.append(_row(name, "PASS" if left[0][name] == right[0][name] else "FAIL",
                                 "Compared ordered native command and settings checks."))
            different = [key for key in RENDERS if left[1][key] != right[1][key]]
            rows.append(_row("native render PNG bytes", "FAIL" if different else "PASS",
                             ", ".join(different) or f"All {len(RENDERS)} image pairs identical."))
            missing = [key for key in DESKTOP if not right[2][key]]
            rows.append(_row("candidate desktop pixels", "FAIL" if missing else "PASS",
                             ", ".join(missing) or f"{len(DESKTOP)} complete native client areas verified against desktop."))
        else:
            rows.append(_row("paired comparison", "FAIL", "Missing native evidence."))
        if len(window_renders) == 2:
            different = [key for key in DESKTOP if window_renders["reference"][key] != window_renders["candidate"][key]]
            rows.append(_row("window WPF PNG bytes", "FAIL" if different else "PASS",
                             ", ".join(different) or f"All {len(DESKTOP)} WPF window pairs identical."))
        try:
            bridge = base / "candidate" / BRIDGE
            if args.reference_source and _sha(_plain(bridge)) != candidate[BRIDGE]:
                raise ValueError("Candidate bridge changed after smoke")
            rows.append(_tray(args, root, bridge, base / "tray-home", out, machine))
        except (OSError, ValueError, TypeError, KeyError, subprocess.SubprocessError) as error:
            rows.append(_row("Explorer tray", "FAIL", f"Incomplete tray evidence ({type(error).__name__})."))
    rows.append(_row("release scope", "UNVERIFIED",
                     "Public desktop ownership, physical input, ordinary startup, power, signing and install/rollback require separate checks."))
    return report

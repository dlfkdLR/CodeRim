"""Compare the independent Rust hook commands with a Windows CLI built before their migration."""

import argparse
import contextlib
import hashlib
import json
import math
import os
from pathlib import Path
import shutil
import statistics
import subprocess
import tempfile
import time
import threading


def cases():
    result = []

    def add(name, data, crash=None):
        if not isinstance(data, bytes):
            data = json.dumps(data, ensure_ascii=True, separators=(",", ":")).encode()
        result.append((name, data, crash or set()))

    for name, data in [
        ("empty", b""),
        ("null", None),
        ("false", False),
        ("number", 2.5),
        ("no-windows", {}),
        ("array", ["status"]),
        ("trailing", b"{}{}"),
        ("comments", b'{"x":1/*x*/}'),
        ("trailing-comma", b'{"x":1,}'),
        ("malformed-number", b'{"x":.2}'),
        ("escaped-other", b'{"ignored":"\\ud800"}'),
        ("wide-integer", b'{"ignored":987654321098765432109876543210987654321}'),
        ("huge-exponent", b'{"ignored":1e99999}'),
        (
            "valid-pair",
            {
                "session_id": "😀",
                "rate_limits": {
                    "five_hour": {"used_percentage": 14, "resets_at": "여름"}
                },
            },
        ),
        ("empty-window", {"rate_limits": {"five_hour": [], "seven_day": None}}),
        (
            "last-duplicate",
            b'{"rate_limits":{"five_hour":{"used_percentage":80,"used_percentage":12.5}}}',
        ),
        (
            "last-null",
            b'{"rate_limits":{"five_hour":{"used_percentage":90}},"rate_limits":null}',
        ),
        (
            "escaped-name",
            b'{"rate_\\u006cimits":{"seven_\\u0064ay":{"used_perc\\u0065ntage":25}}}',
        ),
        ("bad-key-ignored", b'{"\\ud800":0,"session_id":"valid"}'),
        ("strict-utf8", b'{"value":"\xff"}'),
        ("strict-continuations", b'{"value":"\xf0\x9f\x9aX"}'),
        ("split-error", b" " * 1022 + b"\xf0\x9f\x9aZ"),
        ("split-valid", b'{"z":"' + b"a" * 1017 + "🕊".encode() + b'"}'),
        ("truncated-utf8", b'["\xe2\x82'),
        ("array-depth-64", b"[" * 64 + b"]" * 64),
        ("array-depth-65", b"[" * 65 + b"]" * 65),
        ("ignored-depth", b'{"a":' + b"[" * 64 + b"]" * 64 + b"}"),
    ]:
        add(name, data)
    add("unpaired-session", b'{"session_id":"\\ud800"}', {"claude-session-start"})
    add(
        "unpaired-selected-session",
        b'{"session_id":"\\udc00","rate_limits":{"five_hour":{"used_percentage":50}}}',
        {"claude-session-start", "claude-status"},
    )
    add(
        "unpaired-selected-date",
        b'{"rate_limits":{"seven_day":{"used_percentage":19,"resets_at":"\\ud800"}}}',
        {"claude-status"},
    )
    add(
        "unpaired-unselected-date",
        b'{"rate_limits":{"seven_day":{"used_percentage":101,"resets_at":"\\ud800"}}}',
    )
    for i, value in enumerate(
        [
            None,
            "20",
            True,
            False,
            {},
            [],
            0,
            -0.0,
            -1,
            100,
            100.0001,
            0.05,
            0.5,
            2.5,
            50.5,
            99.5,
            12.499999999999998,
            math.nextafter(0.5, 0),
            math.nextafter(1.5, 0),
            math.nextafter(50.5, 100),
            5e-324,
            1e200,
        ]
    ):
        add(
            "percent-" + str(i),
            {
                "rate_limits": {
                    "five_hour": {"used_percentage": value, "resets_at": "2026-11-01"},
                    "seven_day": {"used_percentage": 75.125, "resets_at": 1.7e9},
                },
                "session_id": "synthetic fixture",
            },
        )
    for n in [524287, 524288, 524289]:
        add("unit-limit-" + str(n), b'"' + b"a" * (n - 2) + b'"')
        single = ('"' + ("😀" * ((n - 2) // 2)) + ("a" if n % 2 else "") + '"').encode()
        add("supplementary-limit-" + str(n), single)
    ordinary = json.dumps({"rate_limits": {"five_hour": {"used_percentage": 29.5}}})
    for name, preamble, codec in [
        ("utf8", b"\xef\xbb\xbf", "utf8"),
        ("utf16le", b"\xff\xfe", "utf-16le"),
        ("utf16be", b"\xfe\xff", "utf-16be"),
        ("utf32le", b"\xff\xfe\0\0", "utf-32le"),
        ("utf32be", b"\0\0\xfe\xff", "utf-32be"),
    ]:
        add(name, preamble + ordinary.encode(codec))
    add("bom-replacement", b'\xef\xbb\xbf{"ignored":"\xff"}')
    return result


def split_input(exe, parts, env, timeout=12, *, command="claude-session-start", first_consumed=None):
    # Advance the input generator only after the child's stdin has consumed its fragment.
    with contextlib.ExitStack() as resources:
        if os.name == "nt":
            import _winapi
            import ctypes
            import msvcrt
            import uuid

            name = rf"\\.\pipe\coderim-qa-{uuid.uuid4().hex}"
            # The writer owns the server end. FlushFileBuffers on this end waits for
            # consumption without competing with the next synchronous child ReadFile.
            pipe = _winapi.CreateNamedPipe(
                name, 2 | _winapi.FILE_FLAG_FIRST_PIPE_INSTANCE, 8, 1, 4096, 4096, 0, 0
            )  # PIPE_ACCESS_OUTBOUND, PIPE_REJECT_REMOTE_CLIENTS, byte mode
            writer = resources.enter_context(
                os.fdopen(msvcrt.open_osfhandle(pipe, os.O_WRONLY | os.O_BINARY), "wb", 0)
            )
            reader = resources.enter_context(open(name, "rb", buffering=0))
            flush = ctypes.WinDLL("kernel32", use_last_error=True).FlushFileBuffers
            flush.argtypes, flush.restype = [ctypes.c_void_p], ctypes.c_int

            def write_and_wait(part):
                try:
                    # The CRT can report EINVAL when a reader exits between writes.
                    # Use the named pipe's Win32 result for both write and flush.
                    written, _ = _winapi.WriteFile(pipe, part)
                    if written != len(part):
                        raise RuntimeError(f"Short pipe write: {written} of {len(part)} bytes")
                    if not flush(pipe):
                        raise ctypes.WinError(ctypes.get_last_error())
                except OSError as error:
                    if error.winerror in (109, 232, 233):  # Broken, closing or disconnected.
                        return False
                    raise
                return True
        else:
            import array
            import fcntl
            import termios

            read_fd, write_fd = os.pipe()
            reader = resources.enter_context(os.fdopen(read_fd, "rb", 0))
            writer = resources.enter_context(os.fdopen(write_fd, "wb", 0))

            def write_and_wait(part):
                try:
                    writer.write(part)
                except BrokenPipeError:
                    return False
                available = array.array("i", [0])
                while child.poll() is None:
                    fcntl.ioctl(reader, termios.FIONREAD, available, True)
                    if not available[0]:
                        return True
                    time.sleep(0.005)
                return False

        with subprocess.Popen(
            [exe, command], stdin=reader, stdout=subprocess.PIPE,
            stderr=subprocess.PIPE, env=env,
        ) as child:
            if os.name == "nt":
                reader.close()  # Only the child owns the client while the server flushes.
            expired = threading.Event()

            def terminate():
                expired.set()
                child.kill()

            watchdog = threading.Timer(timeout, terminate)
            watchdog.start()
            fragment = 0
            try:
                for fragment, part in enumerate(parts, start=1):
                    if child.poll() is not None:
                        break
                    try:
                        if not write_and_wait(part):
                            break
                    except OSError as error:
                        raise RuntimeError(
                            f"{exe.name} {command}: failed to send fragment {fragment} ({len(part)} bytes)"
                        ) from error
                    if part and first_consumed is not None:
                        first_consumed(child)
                        first_consumed = None
                writer.close()
                output, error = child.communicate(timeout=timeout)
                if expired.is_set():
                    raise TimeoutError(f"{exe.name} stopped consuming input at fragment {fragment}")
                return child.returncode, output, error
            finally:
                watchdog.cancel()
                watchdog.join()
                writer.close()
                if child.poll() is None:
                    child.kill()



def main():
    p = argparse.ArgumentParser()
    p.add_argument("--candidate", type=Path, required=True)
    p.add_argument("--oracle", type=Path, required=True)
    p.add_argument("--output", type=Path, required=True)
    p.add_argument("--managed-control", type=Path, help="Framework-dependent CodeRim.ProcessFixture apphost")
    args = p.parse_args()

    def digest(data):
        return hashlib.sha256(data).hexdigest()

    packaged = args.candidate.resolve()
    oracle = args.oracle.resolve()
    rows = []
    with tempfile.TemporaryDirectory(prefix="coderim-hook-command-") as temporary:
        base = Path(temporary)
        profile = base / "profile"
        profile.mkdir()
        install = base / "application"
        install.mkdir()
        canary = profile / "unchanged.json"
        canary.write_bytes(b'{"synthetic":"original"}')
        candidate = install / packaged.name
        shutil.copy2(packaged, candidate)
        env = dict(
            os.environ,
            CLAUDE_CONFIG_DIR=str(profile),
            LOCALAPPDATA=str(profile),
            APPDATA=str(profile),
            DOTNET_DbgEnableMiniDump="0",
            DOTNET_CLI_TELEMETRY_OPTOUT="1",
        )
        if os.name == "nt":
            import ctypes

            ctypes.windll.kernel32.SetErrorMode(0x0001 | 0x0002)

        def invoke(exe, cmd, data):
            run = subprocess.run(
                [exe, cmd],
                input=data,
                stdout=subprocess.PIPE,
                stderr=subprocess.PIPE,
                env=env,
                timeout=12,
            )
            return (run.returncode, run.stdout, run.stderr)

        corpus = cases()
        for name, data, crashes in corpus:
            for cmd in ("claude-session-start", "claude-status"):
                expected = invoke(oracle, cmd, data)
                actual = invoke(candidate, cmd, data)
                if cmd in crashes:
                    assert (
                        expected[0] != 0 and b"InvalidOperationException" in expected[2]
                    ), (name, cmd, "known release exception", expected)
                    assert actual == (
                        1,
                        b"",
                        b"Unable to read valid CodeRim data." + os.linesep.encode(),
                    ), (name, cmd, actual)
                else:
                    assert expected == actual, (name, cmd, expected, actual)
                rows.append(
                    (
                        name,
                        cmd,
                        digest(data),
                        expected[0],
                        actual[0],
                        digest(actual[1]),
                        digest(actual[2]),
                    )
                )
        inventories = {}
        def checkpoint(phase, fragments=0):
            print(f"{phase} ({len(rows)} command results, {fragments} fragmented cases)", flush=True)
            args.output.write_text(json.dumps({
                "completed": False, "phase": phase, "commands": len(rows), "splitPipeCases": fragments, **inventories,
            }, indent=2) + "\n", encoding="utf8")

        checkpoint("Comparing fragmented stdin")
        fragmented = [
            (b"\xff", b"\xfe" + "{}".encode("utf-16le")),
            (b"\xff\xfe", b"\0\0" + "{}".encode("utf-32le")),
            (b"\xef", b"\xbb\xbf{}"),
            (b"\xef\xbb", b"\xbf{}"),
            (b'{"session_id":"', b"\xf0\x9f", b'\x98\x80"}'),
            (b" ", b"\xef\xbb\xbf{}"),
        ]
        for index, parts in enumerate(fragmented):
            expected = split_input(oracle, parts, env)
            actual = split_input(candidate, parts, env)
            assert actual == expected, (index, expected, actual)
            checkpoint("Compared fragmented stdin", index + 1)
        # A reader that exits early can produce the same empty result on both sides.
        # This status depends on the numeric value and closing braces in the final fragment.
        status_parts = [b'{"rate_limits":{"five_hour":{"used_percentage":', b'23', b'.5}}}']
        status_output = (0, b"5 hours 24%" + os.linesep.encode(), b"")
        for exe in (oracle, candidate):
            observed = split_input(exe, status_parts, env, command="claude-status")
            assert observed == status_output, (exe, "fragmented quota status", observed)
        split_count = len(fragmented) + 1
        checkpoint("Verified fragmented quota status", split_count)
        modules = None
        public_modules = None
        control_modules = None
        if os.name == "nt":
            from windows_modules import loaded_modules

            def inspect(label, exe, command="claude-status", child_env=env, expected=(0, b"", b"")):
                names = []
                def after_read(child):
                    names.extend(loaded_modules(child))
                    inventories[label] = list(names)
                    checkpoint("Read " + label, split_count)
                outcome = split_input(exe, [b"{", b"}"], child_env, command=command, first_consumed=after_read)
                assert outcome == expected and exe.name.lower() in names, (exe.name, outcome, names)
                return names

            managed_modules = {"coreclr.dll", "clr.dll", "hostfxr.dll"}
            public_modules = inspect("oracleLoadedWindowsModules", oracle)
            # The released self-contained single-file CLI does not have to load
            # a separate runtime DLL. A framework-dependent apphost supplies the
            # positive control for the exact same native module inspection.
            project = Path(__file__).resolve().parents[3] / "Windows/tests/CodeRim.ProcessFixture"
            control = args.managed_control or project / "bin/Release/net10.0/CodeRim.ProcessFixture.exe"
            if args.managed_control is None and not control.is_file():
                control_dir = base / "runtime-control"
                subprocess.run(["dotnet", "build", str(project), "-c", "Release", "-o", str(control_dir),
                                "--artifacts-path", str(base / "control-build")], check=True, timeout=240)
                control = control_dir / "CodeRim.ProcessFixture.exe"
            control_env = dict(env, SYNTHETIC_RUN_DIR=str(base / "control-profile"), SYNTHETIC_UNICODE="runtime-probe")
            control_modules = inspect("frameworkDependentControlModules", control.resolve(), "echo", control_env,
                                      (9, b"runtime-probe" + os.linesep.encode(), b"fixture-error"))
            assert "coreclr.dll" in control_modules, control_modules
            modules = inspect("loadedWindowsModules", candidate)
            assert not managed_modules.intersection(modules), modules
        checkpoint("Measuring standalone startup", split_count)
        timings = {}
        for cmd, data in [
            ("claude-session-start", b'{"session_id":"synthetic"}'),
            (
                "claude-status",
                b'{"rate_limits":{"five_hour":{"used_percentage":23.5}}}',
            ),
        ]:
            samples = {"public": [], "candidate": []}
            for i in range(12):
                for side, exe in (("public", oracle), ("candidate", candidate))[
                    :: 1 if i % 2 == 0 else -1
                ]:
                    now = time.perf_counter_ns()
                    code, _, _ = invoke(exe, cmd, data)
                    assert code == 0
                    samples[side].append((time.perf_counter_ns() - now) / 1e6)
            timings[cmd] = {
                "milliseconds": samples,
                "median": {k: statistics.median(v) for k, v in samples.items()},
            }
        for cmd in ("claude-status", "claude-session-start"):
            wire = b'{"session_id":"fixture","rate_limits":{"five_hour":{"used_percentage":73.25}}}'
            assert (
                invoke(packaged, cmd, wire)
                == invoke(candidate, cmd, wire)
                == invoke(oracle, cmd, wire)
            )
        assert (
            list(profile.iterdir()) == [canary]
            and canary.read_bytes() == b'{"synthetic":"original"}'
        )
        assert list(install.iterdir()) == [candidate]
    out = {
        "completed": True,
        "candidateSha256": digest(packaged.read_bytes()),
        "oracleSha256": digest(oracle.read_bytes()),
        "cases": len(corpus),
        "commands": len(rows),
        "approvedMalformedCases": sum(len(x[2]) for x in corpus),
        "resultDigest": digest(json.dumps(rows).encode()),
        "splitPipeCases": split_count,
        "loadedWindowsModules": modules,
        "oracleLoadedWindowsModules": public_modules,
        "frameworkDependentControlModules": control_modules,
        "platform": os.name,
        "startup": timings,
    }
    args.output.write_text(json.dumps(out, indent=2) + "\n", encoding="utf8")
    print(out["commands"], out["resultDigest"])


if __name__ == "__main__":
    main()

"""Exercise the standalone Rust hook against a temporary CodeRim profile and synthetic official CLI."""

import argparse
from datetime import datetime
import hashlib
import json
import os
import runpy
from pathlib import Path
import shutil
import subprocess
import tempfile
import time


def account_writers(producer):
    """Two overlapping writers, then an independent process reopens their private profile."""
    from concurrent.futures import ThreadPoolExecutor

    with tempfile.TemporaryDirectory(prefix="coderim-writers-") as tmp:
        root = Path(tmp).resolve()
        data = root / "profile"
        data.mkdir()
        env = dict(os.environ, CODERIM_DATA_DIR=str(data), CODEX_HOME=str(root / "unused"),
                   TEMP=str(root.parent), TMP=str(root.parent))

        def run_side(side):
            process = subprocess.run(
                [producer, "writer-" + side], cwd=root, env=env, timeout=75,
                stdout=subprocess.PIPE, check=True,
            )
            result = json.loads(process.stdout)
            if result.pop("side") != side or set(result) != {"cas", "renewal"} or any(
                role not in ("left", "right") for role in result.values()
            ):
                raise RuntimeError("Invalid saved-account writer result")
            return result

        with ThreadPoolExecutor(max_workers=2) as pool:
            left, right = pool.map(run_side, ["left", "right"])
        reopened = run_side("reopen")
        if left != right or left != reopened:
            raise RuntimeError("Processes disagree on the persisted account revisions")
        return dict(casWinner=left["cas"], renewalWinner=left["renewal"], reopened=True,
                    deletedAccountRejected=True, otherRenewalSaved=True, selectionCleared=True)


p = argparse.ArgumentParser(description=__doc__)
p.add_argument("--cli", required=True, type=Path)
p.add_argument(
    "--producer", type=Path, help="Windows WPF vault and account selection probe"
)
p.add_argument("--output", required=True, type=Path)
args = p.parse_args()
cli = args.cli.resolve(strict=True)
here = Path(__file__).resolve().parent
upper = lambda value: hashlib.sha256(value).hexdigest().upper()
body = lambda o: json.dumps(o, separators=(",", ":"), ensure_ascii=False).encode()
accounts = {
    "A": ("one@example.invalid", "local-org"),
    "B": ("two@example.invalid", "local-org"),
}
results = {}
with tempfile.TemporaryDirectory(prefix="coderim-official-hook-") as tmp:
    root = Path(tmp).resolve()
    data, real_cli, outside = root / "app", root / "official", root / "external"
    for folder in (data, real_cli, outside):
        folder.mkdir()
    fixture = real_cli / "claude.exe"
    subprocess.run(["rustc", "-O", here / "official.rs", "-o", fixture], check=True)
    env = {
        **os.environ,
        "CODERIM_DATA_DIR": str(data),
        "CLAUDE_CONFIG_DIR": str(outside),
        "CLAUDE_SECURESTORAGE_CONFIG_DIR": str(outside),
        "PATH": str(real_cli) + os.pathsep + os.environ["PATH"],
    }
    trap = outside / ".credentials.json"
    trap.write_bytes(b"UNRELATED-PRIVATE-CANARY")
    vault = data / "vault"
    snapshot = data / "claude-limits.json"
    root_state = lambda: {
        str(p.relative_to(data)): p.read_bytes() for p in data.rglob("*") if p.is_file()
    }
    identity = lambda k: {
        "loggedIn": True,
        "authMethod": "claude.ai",
        "email": accounts[k][0],
        "orgId": accounts[k][1],
    }

    def provider(value):
        (real_cli / "identity.json").write_bytes(body(value))

    def run(command, payload, raw=False):
        r = subprocess.run(
            [cli, command],
            input=payload if raw else body(payload),
            capture_output=True,
            env=env,
            cwd=root,
            timeout=12,
        )
        return (r.returncode, r.stdout.rstrip(b"\r\n"), r.stderr)

    def expect(label, command, payload, expected=b"", code=0, raw=False):
        result = run(command, payload, raw)
        assert result[0] == code and result[1] == expected, (label, result)
        assert bool(result[2]) == (code != 0), (label, result)
        results[label] = [code, result[1].decode()]
        args.output.write_text(json.dumps({"completed": False, "cases": results}, indent=2) + "\n")

    def select(key):
        action = key or "-"
        if args.producer:
            return subprocess.check_output(
                [args.producer.resolve(), action], cwd=root, env=env, text=True, timeout=20
            ).strip()
        fixture_entry = lambda k: vault / (upper(k.encode()) + ".bin")
        vault.mkdir(exist_ok=True)
        (vault / ".commit.lock").touch()
        selected, entries, meta = map(
            fixture_entry,
            [
                "selected-account:claude",
                "official-accounts:claude",
                "official-hook-identity:claude",
            ],
        )
        if key is None:
            selected.unlink(missing_ok=True)
            return None
        entries.write_bytes(b"opaque official synthetic selection record")
        selected.write_bytes(os.urandom(96))
        email, org = accounts[key]
        scope = upper((str(len(org)) + ":" + org + "subject-" + key).encode())
        meta.write_bytes(
            body(
                dict(
                    id=scope,
                    proof=upper((email + "\0" + org).encode()),
                    executable=str(fixture),
                    selectionVersion=upper(selected.read_bytes()),
                    accountsVersion=upper(entries.read_bytes()),
                )
            )
        )
        return scope

    start = "claude-session-start"
    status = "claude-status"

    def usage(session, value=17, reset=1812345678999):
        return {
            "session_id": session,
            "rate_limits": {
                "five_hour": {"used_percentage": value, "resets_at": reset}
            },
        }

    emit = b"5 hours 17%"
    provider(identity("A"))
    expect("no-selection", status, usage("a"), emit)
    assert root_state() == {}
    A = select("reopen-A" if args.producer else "A")
    checks = root_state()
    expect("status-before-session", status, usage("a"), emit)
    assert root_state() == checks
    expect("session-A", start, {"session_id": "a"})
    expect("first-publish", status, usage("a"), emit)
    state = json.loads(snapshot.read_bytes())
    assert state["accountScope"] == A and state["rate_limits"]["five_hour"] == {
        "used_percentage": 17.0,
        "resets_at": 1812345678,
    }

    def check_dashboard(scope):
        if args.producer:
            result = json.loads(
                subprocess.check_output(
                    [args.producer.resolve(), "read"], cwd=root, env=env, timeout=20
                )
            )
            assert result["Id"] == "claude" and result["Windows"][0]["UsedPercent"] in (
                17,
                82,
            ), result
            assert json.loads(snapshot.read_bytes())["accountScope"] == scope

    check_dashboard(A)
    saved = snapshot.read_bytes()
    split_input = runpy.run_path(str(here.parent / "windows-hook-input/check.py"))["split_input"]
    for before, after in [("A", "B"), ("B", "A")]:
        session = f"changed-provider-{before}-{after}"
        print(f"Checking official login during fragmented input: {session}", flush=True)
        provider(identity(before))

        def switched_stdin():
            yield b'{"session_id":"'
            # The real pipe probe has observed the child consume its first fragment.
            provider(identity(after))
            yield session.encode() + b'"}'

        assert split_input(cli, switched_stdin(), env) == (0, b"", b"")
        provider(identity("A"))
        expect(session, status, usage(session, 54), b"5 hours 54%")
        assert snapshot.read_bytes() == saved, session
    for i, invalid in enumerate(
        [
            {},
            {"loggedIn": False},
            identity("B"),
            {**identity("A"), "authMethod": "api_key"},
            {**identity("A"), "orgId": "other"},
            {**identity("A"), "email": ""},
        ]
    ):
        provider(invalid)
        before = root_state()
        expect("unverified-" + str(i), status, usage("a"), emit)
        expect("unverified-start-" + str(i), start, {"session_id": "unbound-" + str(i)})
        assert root_state() == before
    provider(identity("A"))
    expect("input-error", status, b"{", code=1, raw=True)
    assert snapshot.read_bytes() == saved

    def racing(cmd, session, change, label):
        (real_cli / "observed").unlink(missing_ok=True)
        (real_cli / "pause").touch()
        proc = subprocess.Popen(
            [cli, cmd],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            env=env,
            cwd=root,
        )
        proc.stdin.write(body(usage(session)))
        proc.stdin.close()
        proc.stdin = None
        t = time.monotonic() + 4
        while not (real_cli / "observed").exists() and time.monotonic() < t:
            time.sleep(0.01)
        assert (real_cli / "observed").exists(), label
        try:
            change()
        finally:
            (real_cli / "pause").unlink(missing_ok=True)
            out, err = proc.communicate(timeout=8)
        assert proc.returncode == 0 and not err, (label, proc.returncode, out, err)
        results[label] = [proc.returncode, out.strip().decode()]

    racing(status, "a", lambda: select("B"), "switch-during-status")
    assert snapshot.read_bytes() == saved
    provider(identity("B"))
    expect("A-not-rebound", start, {"session_id": "a"})
    expect("A-not-assigned-to-B", status, usage("a"), emit)
    assert snapshot.read_bytes() == saved
    racing(start, "switching", lambda: select("A"), "switch-during-session")
    provider(identity("A"))
    expect("aborted-registration", status, usage("switching"), emit)
    expect("old-selection-generation", status, usage("a"), emit)
    assert snapshot.read_bytes() == saved
    B = select("B")
    provider(identity("B"))
    expect("session-B", start, {"session_id": "b"})
    backup = snapshot.read_bytes()
    snapshot.unlink()
    snapshot.mkdir()
    expect("failed-publication", status, usage("b"), code=1)
    assert not list(vault.glob(".hook-*.tmp"))
    snapshot.rmdir()
    snapshot.write_bytes(backup)
    expect("retry", status, usage("b", 82, "2027-07-09T08:07:06.39Z"), b"5 hours 82%")
    assert json.loads(snapshot.read_bytes())["accountScope"] == B
    check_dashboard(B)
    def instant(text):
        return datetime.fromisoformat(text.replace("Z", "+00:00")).timestamp() if text else None

    def assert_dashboard_reset(label, expected):
        reading = json.loads(subprocess.check_output(
            [args.producer.resolve(), "read"], cwd=root, env=env, timeout=20
        ))
        window = reading["Windows"][0]
        assert window["UsedPercent"] == 82 and instant(window.get("ResetsAt")) == expected, (label, window)

    for label, reset, seconds in [
        ("fractional-legacy-reset", "7/9/2027 8:07:06.987 AM +00:00", 1815120426),
        ("earlier-than-epoch", "12/31/1969 11:59:59 PM +00:00", None),
        ("unusable-large-reset", "여" * 360_000, None),
        ("large-valid-date", "\u3000" * 360_000 + "7/9/2027 8:07:06.987 AM +00:00", 1815120426),
        ("rounded-second", "2027-07-09T08:07:06.99999999Z", 1815120427),
    ]:
        expect(label, status, usage("b", 82, reset), b"5 hours 82%")
        assert snapshot.stat().st_size <= 1_048_576, label
        if args.producer:
            assert_dashboard_reset(label, seconds)
    if args.producer:
        current = snapshot.read_bytes()
        try:
            stored = json.loads(current)
            assert isinstance(stored["captureResetText"], str)
            for label, captured, reset, expected in [
                ("capture-cross-positive", "2024-02-28T23:30:00Z", "8:07:06 +04:30", "2024-02-29T03:37:06Z"),
                ("capture-cross-negative", "2024-02-29T00:30:00Z", "11:59 PM -08:00", "2024-02-29T07:59:00Z"),
                ("restored-leap-day", "2024-02-28T23:30:00Z", "2/29", "2024-02-29T00:00:00Z"),
                ("restored-non-leap-year", "2023-02-28T23:30:00Z", "2/29", None),
                ("next-year-at-offset", "2024-12-31T23:50:00Z", "00:15 +14:00", "2024-12-31T10:15:00Z"),
            ]:
                stored["captureResetText"] = captured
                stored["rate_limits"]["five_hour"]["resets_at"] = reset
                snapshot.write_bytes(body(stored))
                assert_dashboard_reset(label, instant(expected))
                results[label] = [0, expected]
        finally:
            snapshot.write_bytes(current)
    if os.name == "nt":
        import ctypes
        from ctypes import wintypes

        kernel = ctypes.WinDLL("kernel32", use_last_error=True)
        kernel.CreateFileW.argtypes = [
            wintypes.LPCWSTR,
            wintypes.DWORD,
            wintypes.DWORD,
            ctypes.c_void_p,
            wintypes.DWORD,
            wintypes.DWORD,
            wintypes.HANDLE,
        ]
        kernel.CreateFileW.restype = wintypes.HANDLE
        kernel.CloseHandle.argtypes = [wintypes.HANDLE]
        pinned = kernel.CreateFileW(str(snapshot), 0x80000000, 1, None, 3, 0x80, None)
        assert pinned not in (None, wintypes.HANDLE(-1).value), ctypes.get_last_error()
        old = snapshot.read_bytes()
        try:
            expect("live-target-retains-quota", status, usage("b"), code=1)
            assert snapshot.read_bytes() == old and not list(vault.glob(".hook-*.tmp"))
        finally:
            kernel.CloseHandle(pinned)
        expect("released-target-retries", status, usage("b"), emit)
    saved = snapshot.read_bytes()
    select(None)
    before = root_state()
    expect("removed", status, usage("b"), emit)
    assert root_state() == before and snapshot.read_bytes() == saved
    assert trap.read_bytes() == b"UNRELATED-PRIVATE-CANARY" and list(
        outside.iterdir()
    ) == [trap]
writers = account_writers(args.producer.resolve(strict=True)) if args.producer else None
args.output.write_text(
    json.dumps(
        {
            "completed": True,
            "platform": os.name,
            "cliSha256": upper(cli.read_bytes()),
            "actualWpfDpapi": args.producer is not None,
            "cases": results,
            **({"accountWriters": writers} if writers is not None else {}),
        },
        indent=2,
    )
    + "\n"
)
print(len(results), "owned hook operations passed")

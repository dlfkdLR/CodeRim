"""Verify native and typed fallback routing at the installed public CLI entry point."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

installed = Path(sys.argv[1]).resolve(strict=True)
with tempfile.TemporaryDirectory(prefix="coderim-installed-cli-") as directory:
    root = Path(directory)
    profile = root / "claude-profile"
    profile.mkdir()
    env = dict(os.environ, CODERIM_DATA_DIR=str(root), CLAUDE_CONFIG_DIR=str(profile))
    alone = root / installed.name
    shutil.copy2(installed, alone)

    def run(exe, *args, input_bytes=b"{}"):
        return subprocess.run([exe, *args], input=input_bytes, env=env, cwd=root,
                              capture_output=True, timeout=15)

    for command in ("help", "version"):
        actual = run(alone, command)
        complete = run(installed, command)
        assert actual.returncode == complete.returncode == 0
        assert actual.stdout == complete.stdout and not actual.stderr and not complete.stderr

    snapshot = root / "extended.json"
    snapshot.write_text(json.dumps({"schemaVersion": 1, "generatedAt": "2026-01-02T03:04:05Z",
                                    "providers": [], "futureField": ["한글", 43]}), encoding="utf-8")
    args = ("usage", "--snapshot", str(snapshot), "--format", "json")
    extended = run(alone, *args)
    assert extended.returncode == 0 and not extended.stderr and json.loads(extended.stdout)["providers"] == []
    complete = run(installed, *args)
    assert (extended.returncode, extended.stdout, extended.stderr) == (complete.returncode, complete.stdout, complete.stderr)
    # A local wall-clock date needs the platform's actual UTC offset.
    snapshot.write_text(json.dumps({"schemaVersion": 1, "generatedAt": "2026-01-02T03:04:05",
                                    "providers": []}), encoding="utf-8")
    complete = run(installed, *args)
    assert complete.returncode == 0 and not complete.stderr, (complete.stdout, complete.stderr)
    assert json.loads(complete.stdout)["providers"] == []
    standalone = run(alone, *args)
    assert (standalone.returncode, standalone.stdout, standalone.stderr) == (0, complete.stdout, b"")
    # Both executable layouts normalize the explicit negative-zero offset.
    snapshot.write_text(json.dumps({"schemaVersion": 1, "generatedAt": "2026-01-02T03:04:05-00:00",
                                    "providers": []}), encoding="utf-8")
    typed = run(installed, *args)
    assert typed.returncode == 0 and not typed.stderr
    assert json.loads(typed.stdout)["generatedAt"] == "2026-01-02T03:04:05+00:00"
    direct = run(alone, *args)
    assert (direct.returncode, direct.stdout, direct.stderr) == (0, typed.stdout, b"")
    # A large quota-only file runs through the shipped executable without a CLR
    # helper. A broken cached value still invalidates the installed command.
    large = root / "large-quotas.json"
    window = {"id": "quota", "name": "Quota", "durationMinutes": 60}
    reading = {"id": "codex", "state": "ready", "windows": [window]}
    cached = dict(reading, message="x" * (2 * 1024 * 1024))
    record = {"id": "codex", "name": "Codex", "enabled": True, "limits": reading, "cachedLimits": cached}
    document = {"schemaVersion": 1, "generatedAt": "2024-01-02T00:00:00Z", "providers": [record]}
    large.write_text(json.dumps(document), encoding="utf-8")
    quota_args = ("tokens", "--snapshot", str(large), "--format", "json")
    packaged = run(installed, *quota_args)
    native = run(alone, *quota_args)
    assert (native.returncode, native.stdout, native.stderr) == (0, packaged.stdout, b"")
    assert packaged.returncode == 0 and not packaged.stderr
    assert [item["id"] for item in json.loads(native.stdout)["providers"]] == ["codex"]
    cached["windows"] = [dict(window, usedCount=-1)]
    large.write_text(json.dumps(document), encoding="utf-8")
    invalid = run(installed, *quota_args)
    assert invalid.returncode == 1 and not invalid.stdout and b"Unable to read valid CodeRim data." in invalid.stderr
    # Ordinary punctuated fields are omitted by the standalone projection.
    snapshot.write_text(json.dumps({"schemaVersion": 1, "generatedAt": "2026-01-02T03:04:05-00:00",
                                    "providers": [], "fixture-extension": True}), encoding="utf-8")
    direct = run(alone, *args)
    assert (direct.returncode, direct.stdout, direct.stderr) == (0, typed.stdout, b"")
    # An alternate case of a known field still exercises the installed private reader.
    snapshot.write_text(json.dumps({"schemaVersion": 1, "generatedAt": "2026-01-02T03:04:05-00:00",
                                    "providers": [], "SchemaVersion": 33}), encoding="utf-8")
    handed_off = run(installed, *args)
    assert (handed_off.returncode, handed_off.stdout, handed_off.stderr) == (0, typed.stdout, b"")
    for command, data, stdout in [
        ("claude-session-start", b'{"session_id":"fixture"}', b""),
        ("claude-status", b'{"rate_limits":{"five_hour":{"used_percentage":23.5}}}', b"5 hours 24%"),
    ]:
        direct = run(alone, command, input_bytes=data)
        packaged = run(installed, command, input_bytes=data)
        assert direct.returncode == packaged.returncode == 0, (command, direct.stderr, packaged.stderr)
        assert direct.stdout == packaged.stdout and direct.stdout.rstrip(b"\r\n") == stdout
        assert not direct.stderr and not packaged.stderr
    assert not list(profile.iterdir())
    for argv in (args, ("claude-connect",), ("claude-disconnect",)):
        isolated = run(alone, *argv)
        assert isolated.returncode == 1 and not isolated.stdout, (argv, isolated.returncode, isolated.stdout, isolated.stderr)
        assert b"CodeRimCLIHost could not be found" in isolated.stderr, isolated.stderr
    print("PASS installed Rust help/version/hook input, typed snapshot, and explicit missing-host errors for snapshot and hook installation")

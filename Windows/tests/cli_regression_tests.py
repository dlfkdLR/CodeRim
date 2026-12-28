"""Process-level checks using synthetic snapshots; no provider requests."""
import datetime
import json
import os
import pathlib
import subprocess
import sys
import tempfile

runner = sys.argv[1:]
assert runner, "Pass the CLI executable, or dotnet and the CLI DLL"
preview = runner[-2:] == ["--profile", "windows"]
now = datetime.datetime.now(datetime.timezone.utc)


def fixture_env(root):
    # Keep the existing CLI's output location unchanged. In preview tests
    # the legacy variable is a trap: no output may appear there.
    return dict(os.environ, HOME=str(root), USERPROFILE=str(root),
                LOCALAPPDATA=str(root / "local"), APPDATA=str(root / "roaming"),
                CODEX_HOME=str(root / "codex"), CLAUDE_CONFIG_DIR=str(root / "claude"),
                CODERIM_DATA_DIR=str(root / ("stable" if preview else "data")),
                CODERIM_PREVIEW_DATA_DIR=str(root / "data"))


def snapshot_command(args, **options):
    root = pathlib.Path(args[args.index("--snapshot") + 1]).resolve().parent
    return subprocess.run(args, env=fixture_env(root), **options)


with tempfile.TemporaryDirectory(prefix="coderim-cli-review-") as directory:
    path = pathlib.Path(directory) / "snapshot.json"
    for age in (0, 3600):
        timestamp = (now - datetime.timedelta(seconds=age)).isoformat()
        snapshot = {"schemaVersion": 1, "generatedAt": now.isoformat(), "providers": [
            {"id": "codex", "name": "Codex", "enabled": True,
             "localUsage": {"scope": "this-pc", "state": "partial", "updatedAt": timestamp,
                            "periodsAsOf": timestamp, "timeZoneIdentifier": "UTC",
                            "totals": {"today": {"inputTokens": 100, "cachedInputTokens": 0,
                                                "outputTokens": 10, "cacheWriteInputTokens": None}}},
             "limits": {"id": "codex", "state": "ready", "windows": [], "updatedAt": now.isoformat()}}]}
        path.write_text(json.dumps(snapshot), encoding="utf-8")
        args = runner + ["tokens", "--snapshot", str(path)]
        text = snapshot_command(args, check=True, capture_output=True, text=True, encoding="utf-8", timeout=10).stdout
        assert "partial" in text and "110 tokens" in text, text
        if age:
            assert "stale" in text, text
        structured = json.loads(snapshot_command(args + ["--format", "json"], check=True,
                                               capture_output=True, text=True, encoding="utf-8", timeout=10).stdout)
        assert structured["providers"][0]["localUsage"]["state"] == "partial"
print("PASS: CLI preserves partial quality in fresh/stale text and JSON (4 process checks)")

# Fresh publication timestamps must not erase an explicit failed-read state.
with tempfile.TemporaryDirectory(prefix="coderim-cli-failed-local-") as directory:
    path = pathlib.Path(directory) / "snapshot.json"
    for state, stale in (("stale", False), ("partial", True), ("unavailable", False), ("error", False)):
        snapshot = {"schemaVersion": 1, "generatedAt": now.isoformat(), "providers": [
            {"id": "codex", "name": "Codex", "enabled": True,
             "localUsage": {"scope": "this-pc", "state": state, "stale": stale,
                            "updatedAt": now.isoformat(), "periodsAsOf": now.isoformat(),
                            "timeZoneIdentifier": "UTC", "totals": {"today": {
                                "inputTokens": 100, "cachedInputTokens": 0, "outputTokens": 10}}},
             "limits": {"id": "codex", "state": "unavailable", "windows": []}}]}
        path.write_text(json.dumps(snapshot), encoding="utf-8")
        text = snapshot_command(runner + ["tokens", "--snapshot", str(path)], check=True,
                              capture_output=True, text=True, encoding="utf-8", timeout=10).stdout
        if state in ("unavailable", "error"):
            assert "unavailable" in text and "110 tokens" not in text and "Input" not in text, text
        else:
            assert "stale" in text and "110 tokens" in text, text
            if state == "partial":
                assert "partial" in text, text
print("PASS: CLI respects explicit stale, stale partial and unavailable local readings")

with tempfile.TemporaryDirectory(prefix="coderim-cli-units-") as directory:
    path = pathlib.Path(directory) / "snapshot.json"
    timestamp = now.isoformat()
    snapshot = {"schemaVersion": 1, "generatedAt": timestamp, "providers": [
        {"id": "crof", "name": "Crof", "enabled": True,
         "limits": {"id": "crof", "state": "ready", "updatedAt": timestamp,
                    "windows": [{"id": "credits", "name": "Credits", "usedPercent": 25,
                                 "displayValue": "$123.45", "durationMinutes": 0}]}}]}
    path.write_text(json.dumps(snapshot), encoding="utf-8")
    output = snapshot_command(runner + ["limits", "--snapshot", str(path)],
                            check=True, capture_output=True, text=True, encoding="utf-8", timeout=10).stdout
    assert "25% used" in output and "$123.45" in output, output
print("PASS: CLI retains the original currency alongside a reported percentage")

# Account fixtures are confined to the temporary directory and contain no real credentials.
with tempfile.TemporaryDirectory(prefix="coderim-claude-review-") as directory:
    root = pathlib.Path(directory).resolve()
    config = root / "claude"
    config.mkdir()
    output = root / "data"
    env = fixture_env(root)
    def login(name):
        (config / ".credentials.json").write_text(json.dumps({"claudeAiOauth": {
            "accessToken": "synthetic-access", "refreshToken": "synthetic-refresh",
            "expiresAt": 2000000000000, "scopes": ["user:inference"], "subscriptionType": "pro"}}), encoding="utf-8")
        (config / ".claude.json").write_text(json.dumps({"oauthAccount": {
            "emailAddress": name + "@example.invalid", "organizationUuid": "org-" + name,
            "accountUuid": "account-" + name}}), encoding="utf-8")
    def invoke(command, session):
        payload = json.dumps({"session_id": session, "rate_limits": {"five_hour": {"used_percentage": 53}}})
        result = subprocess.run(runner + [command], input=payload, capture_output=True, text=True, encoding="utf-8",
                                timeout=15, env=env, check=True)
        return result.stdout
    snapshot = output / "claude-limits.json"
    login("A")
    invoke("claude-status", "A-session")
    assert not snapshot.exists(), "Unregistered session was attributed"
    invoke("claude-session-start", "A-session")
    invoke("claude-status", "A-session")
    original = snapshot.read_bytes()
    login("B")
    invoke("claude-session-start", "A-session")
    invoke("claude-status", "A-session")
    assert snapshot.read_bytes() == original, "Old session was relabeled to B"
    invoke("claude-session-start", "B-session")
    invoke("claude-status", "B-session")
    current = snapshot.read_bytes()
    assert current != original
    (config / ".credentials.json").unlink()
    invoke("claude-status", "B-session")
    assert snapshot.read_bytes() == current, "Unknown login replaced account quota"
    if preview:
        assert not (root / "stable").exists(), "Preview wrote into the previous release's folder"
print("PASS: CLI session bindings reject cross-account and unknown-account writes")


# Redirected text must not depend on the Windows console code page, and JSON
# input/output must retain identities outside that code page.
with tempfile.TemporaryDirectory(prefix="coderim-cli-unicode-") as directory:
    path = pathlib.Path(directory) / "snapshot.json"
    timestamp = now.isoformat()
    name = "테스트 日本語 🧪"
    label = "한도 🧮"
    value = "余额 € 12.50"
    snapshot = {"schemaVersion": 1, "generatedAt": timestamp, "providers": [
        {"id": "codex", "name": name, "enabled": True,
         "limits": {"id": "codex", "state": "ready", "updatedAt": timestamp,
                    "windows": [{"id": "unicode", "name": label, "displayValue": value, "durationMinutes": 0}]}}]}
    path.write_text(json.dumps(snapshot, ensure_ascii=False), encoding="utf-8")
    raw = snapshot_command(runner + ["usage", "--snapshot", str(path)], check=True,
                         capture_output=True, timeout=10).stdout
    assert not raw.startswith(b"\\xef\\xbb\\xbf"), "Redirected output unexpectedly has a UTF-8 BOM"
    text = raw.decode("utf-8", errors="strict")
    assert name in text and label in text and value in text, text
    data = json.loads(snapshot_command(runner + ["limits", "--snapshot", str(path), "--format", "json"],
                                    check=True, capture_output=True, timeout=10).stdout.decode("utf-8", errors="strict"))
    assert data["providers"][0]["name"] == name
    assert data["providers"][0]["limits"]["windows"][0]["displayValue"] == value
print("PASS: CLI redirected text and JSON preserve Korean, Japanese, emoji and currency as BOM-free UTF-8")


# The public Limits surface is separate from the account-scoped restart cache.
with tempfile.TemporaryDirectory(prefix="coderim-cli-quota-cache-") as directory:
    path = pathlib.Path(directory) / "snapshot.json"
    weekly = {"id": "codex.secondary", "name": "Weekly", "usedPercent": 40,
              "durationMinutes": 10080, "resetsAt": (now + datetime.timedelta(days=3)).isoformat()}
    five_hour = {"id": "codex.primary", "name": "5 hours", "usedPercent": 95,
                 "durationMinutes": 300, "resetsAt": (now - datetime.timedelta(minutes=1)).isoformat()}
    credits = {"id": "rate-limit-reset-credits", "name": "Reset credits", "remainingCount": 2,
               "durationMinutes": 0}
    display = {"id": "codex", "state": "ready", "updatedAt": now.isoformat(), "windows": [weekly]}
    cached = {**display, "windows": [five_hour, weekly, credits]}
    snapshot = {"schemaVersion": 1, "generatedAt": now.isoformat(), "providers": [
        {"id": "codex", "name": "Codex", "enabled": True, "accountScope": "synthetic-owner",
         "limits": display, "cachedLimits": cached}]}
    path.write_text(json.dumps(snapshot), encoding="utf-8")
    before = path.read_bytes()
    for command in ("usage", "limits"):
        output = snapshot_command(runner + [command, "--snapshot", str(path)], check=True,
                                capture_output=True, text=True, encoding="utf-8", timeout=10).stdout
        assert "Weekly" in output and "5 hours" not in output and "Reset credits" not in output, output
        data = json.loads(snapshot_command(runner + [command, "--snapshot", str(path), "--format", "json"],
                                         check=True, capture_output=True, timeout=10).stdout)
        provider = data["providers"][0]
        assert provider["limits"]["state"] == "ready", provider
        assert [w["id"] for w in provider["limits"]["windows"]] == ["codex.secondary"], provider
        assert "cachedLimits" not in provider and "accountScope" not in provider, provider
    assert path.read_bytes() == before, "CLI modified the desktop restart cache"
    snapshot["providers"][0]["limits"] = {"id": "codex", "state": "needsAuth", "windows": []}
    path.write_text(json.dumps(snapshot), encoding="utf-8")
    output = snapshot_command(runner + ["limits", "--snapshot", str(path)], check=True,
                            capture_output=True, text=True, encoding="utf-8", timeout=10).stdout
    assert "Weekly" not in output and "5 hours" not in output and "Reset credits" not in output, output
print("PASS: CLI publishes only visible quotas and never falls back to the retained restart cache")

with tempfile.TemporaryDirectory(prefix="coderim-cli-account-display-") as directory:
    path = pathlib.Path(directory) / "snapshot.json"
    snapshot = {"schemaVersion": 1, "generatedAt": now.isoformat(), "providers": [
        {"id": "poe", "name": "Poe", "enabled": True,
         "limits": {"id": "poe", "state": "ready", "updatedAt": now.isoformat(),
                    "account": {"label": "private-fixture@example.invalid", "source": "api"},
                    "windows": [{"id": "quota", "name": "Quota", "usedPercent": 25}]}}]}
    path.write_text(json.dumps(snapshot), encoding="utf-8")
    original = path.read_bytes()
    for command in ("usage", "limits", "tokens"):
        for extra in ([], ["--format", "json"]):
            output = snapshot_command(runner + [command, "--snapshot", str(path)] + extra,
                                    check=True, capture_output=True, text=True, encoding="utf-8", timeout=10).stdout
            assert "private-fixture@example.invalid" not in output, output
            assert '"account"' not in output, output
    assert path.read_bytes() == original
print("PASS: display-only provider identity stays out of CLI output (6 process checks)")

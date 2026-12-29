#!/usr/bin/env python3
"""Real desktop -> SQLite -> atomic v1 -> standalone CLI and migration checks."""
from pathlib import Path
import hashlib
import json
import os
import sqlite3
import subprocess
import sys
import tempfile
import unittest

HERE = Path(__file__).resolve().parent
BIN = Path(sys.argv.pop(1)).resolve()
EXE = ".exe" if sys.platform == "win32" else ""
APP = BIN / ("coderim-desktop" + EXE)
CLI = BIN / ("coderim-preview" + EXE)
BRIDGE = BIN / ("coderim-claude-bridge" + EXE)
TIME = ["--as-of", "2026-01-15T12:00:00Z", "--zone", "UTC"]


def legacy(folder, profile):
    src = HERE / "baseline" / profile
    tables = {"CodexMeter": "codex", "Claude": "claude"} if profile == "macos" else {"usage": "usage"}
    folder.mkdir()
    for destination, source in tables.items():
        db = sqlite3.connect(folder / (destination + ".sqlite"))
        try:
            if profile == "macos":
                db.executescript((src / "schema.sql").read_text(encoding="utf-8"))
            db.executescript((src / (source + ".sql")).read_text(encoding="utf-8"))
        finally:
            db.close()


def state(folder):
    return {p.name: hashlib.sha256(p.read_bytes()).hexdigest() for p in folder.glob("*.sqlite")}


class Desktop(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name).resolve()

    def environment(self, data):
        env = dict(os.environ, HOME=str(self.root), USERPROFILE=str(self.root),
                   LOCALAPPDATA=str(self.root / "local"), APPDATA=str(self.root / "roaming"),
                   CODEX_HOME=str(self.root / "codex"), CLAUDE_CONFIG_DIR=str(self.root / "test config"),
                   CODERIM_DATA_DIR=str(self.root / "stable"))
        if data is None:
            env.pop("CODERIM_PREVIEW_DATA_DIR", None)
        else:
            env["CODERIM_PREVIEW_DATA_DIR"] = str(data)
        return env

    def invoke(self, profile, command, success=True):
        output = subprocess.run(command, capture_output=True, text=True, encoding="utf-8",
                                env=self.environment(self.root / profile), timeout=30)
        self.assertEqual(output.returncode == 0, success, output.stderr)
        return output.stdout

    def app(self, profile, *args, success=True):
        return self.invoke(profile, [APP, *args, *TIME, "--profile", profile], success)

    def enabled(self, profile, rows):
        enabled = [r for r in rows if r["enabled"]]
        self.assertEqual(len({r["id"] for r in rows}), len(rows))
        if profile == "macos":
            self.assertEqual(len(rows), 70)
            for row in rows:
                if not row["enabled"]:
                    self.assertEqual(row["limits"]["state"], "disabled")
                    self.assertEqual(row["limits"]["windows"], [])
                    self.assertFalse(any(k in row for k in ("localUsage", "history", "plan")))
        else:
            self.assertEqual(rows, enabled)
        return enabled

    def tokens(self, profile):
        text = self.invoke(profile, [CLI, "--profile", profile, "tokens", "--provider", "codex"])
        self.assertIn("1,200 tokens", text)
        self.assertIn("400", text)

    if sys.platform in ("darwin", "win32"):
        def test_native_buttons_to_snapshot_and_installed_cli(self):
            profile = "macos" if sys.platform == "darwin" else "windows"
            data = self.root / profile
            self.invoke(profile, [APP, "--self-test-flow", data])
            self.invoke(profile, [APP, "--self-test-flow", data], success=False)
            self.tokens(profile)
            text = self.invoke(profile, [CLI, "--profile", profile, "tokens", "--provider", "claude"])
            self.assertIn("200 tokens", text)
            self.assertIn("40", text)
            status = self.invoke(profile, [CLI, "--profile", profile, "doctor"])
            self.assertIn("Snapshot ok", status)
            self.assertIn("Enabled providers 2", status)
            self.assertNotIn("Orion", status)
            self.assertNotIn("Lyra", status)

    def test_two_profiles_and_append_replay(self):
        for profile in ["macos", "windows"]:
            with self.subTest(profile=profile):
                folder = HERE / "baseline/macos/inputs"
                scans = json.loads(self.app(profile, "--scan", folder))
                self.assertEqual([item["events"] for item in scans], [4, 3])
                self.tokens(profile)
                replay = json.loads(self.app(profile, "--scan", folder))
                self.assertTrue(all(item["parsedBytes"] == item["changed"] == 0 for item in replay))
                self.tokens(profile)
                data = self.root / profile
                raw = (data / "snapshot.json").read_text(encoding="utf-8")
                self.assertNotIn("Orion", raw)
                self.assertNotIn("session_id", raw)
                self.assertNotIn("synthetic-image", raw)

    def test_mac_disabled_entries_are_public_only_and_old_files_are_not_invented(self):
        self.app("macos", "--scan", HERE / "baseline/macos/inputs")
        base = [CLI, "--profile", "macos", "usage", "--json"]
        def query(*extra):
            return json.loads(self.invoke("macos", [*base, *extra]))["providers"]
        enabled = query()
        self.assertEqual([p["id"] for p in enabled], ["codex", "claude"])
        rows = query("--provider", "all")
        self.assertEqual(self.enabled("macos", rows), enabled)
        [direct] = query("--provider", "copilot")
        self.assertFalse(direct["enabled"])
        self.assertEqual(direct["limits"]["state"], "disabled")
        path = self.root / "macos" / "snapshot.json"
        original = json.loads(path.read_bytes())
        original["providers"] = [p for p in original["providers"] if p["enabled"]]
        path.write_text(json.dumps(original), encoding="utf-8")
        old = subprocess.run([*base, "--provider", "copilot"], capture_output=True,
                             env=self.environment(self.root / "macos"), timeout=10)
        self.assertEqual(old.returncode, 69)

    def test_mac_checks_unchanged_sources_without_relabeling_old_events(self):
        profile = "macos"
        logs = self.root / "idle"
        log = logs / "codex" / "idle.jsonl"
        log.parent.mkdir(parents=True)
        meta = json.dumps({"type": "session_meta", "payload": {"id": "idle", "model": "gpt-5.5"}})
        log.write_text(meta + "\n" + self.codex_reading(15, 50, 1200, 1200), encoding="utf-8")
        snapshot = self.root / profile / "snapshot.json"

        def scan(at, changed):
            now = "2026-01-15T12:" + at + ":00Z"
            args = [APP, "--scan", logs, "--profile", profile, "--as-of", now, "--zone", "UTC"]
            [result] = json.loads(self.invoke(profile, args))
            self.assertEqual(result["changed"] > 0, changed)
            data = json.loads(snapshot.read_bytes())
            [enabled] = self.enabled(profile, data["providers"])
            return data["generatedAt"], enabled["localUsage"]

        first, usage = scan("00", True)
        self.assertEqual(usage["updatedAt"], first)
        second, usage = scan("10", False)
        self.assertNotEqual(first, second)
        self.assertEqual(usage["updatedAt"], second)
        self.assertEqual(usage["totals"]["today"]["totalTokens"], 1200)
        log.unlink()
        third, usage = scan("20", False)
        self.assertEqual(usage["periodsAsOf"], third)
        self.assertEqual(usage["updatedAt"], second)
        self.assertEqual(usage["totals"]["today"]["totalTokens"], 1200)
        doctor = json.loads(self.invoke(profile, [CLI, "--profile", profile, "doctor", "--json"]))
        self.assertEqual(doctor["latestSourceCheckAt"], second)
        self.assertEqual(doctor["publishedAt"], third)
        before = snapshot.read_bytes()
        report = json.loads(self.app(profile, "--recover"))
        self.assertEqual(report["providers"][0]["localUsage"]["updatedAt"], second)
        self.assertEqual(snapshot.read_bytes(), before)

    def test_mac_switch_review_rechecks_current_and_retains_new_usage(self):
        profile = "macos"
        old = self.root / "swift"
        legacy(old, profile)
        original = state(old)
        base = self.root / "logs"
        log = base / "codex" / "active.jsonl"
        log.parent.mkdir(parents=True)
        meta = json.dumps({"type": "session_meta", "payload": {"id": "active", "model": "gpt-5.5"}})
        log.write_text(meta + "\n" + self.codex_reading(15, 40, 432, 432), encoding="utf-8")
        self.app(profile, "--scan", base)
        snapshot = self.root / profile / "snapshot.json"

        def recover_total():
            rows = json.loads(self.app(profile, "--recover"))["providers"]
            codex = next(p for p in rows if p["id"] == "codex")
            return codex["localUsage"]["totals"]["today"]["totalTokens"]

        self.assertEqual(recover_total(), 432)
        preview = json.loads(self.app(profile, "--preview-migration", old))
        self.assertGreater(preview["retainBytes"], 0)
        self.assertFalse(preview["blockedByDeletions"])
        self.assertEqual(preview["active"][0]["after"]["events"], 1)
        with log.open("a", encoding="utf-8") as handle:
            handle.write(self.codex_reading(15, 42, 450, 18))
        self.app(profile, "--scan", base)
        before = snapshot.read_bytes()
        self.app(profile, "--migrate", old, "--confirm", preview["confirmation"], success=False)
        self.assertEqual(snapshot.read_bytes(), before)
        self.assertEqual(recover_total(), 450)
        preview = json.loads(self.app(profile, "--preview-migration", old))
        self.app(profile, "--migrate", old, "--confirm", preview["confirmation"])
        self.assertEqual(recover_total(), 1200)
        self.assertEqual(json.loads(self.app(profile, "--recovery-copies")), [])
        [kept] = json.loads(self.app(profile, "--kept-histories"))
        self.assertIsNone(kept["expiresAt"])
        self.assertFalse(kept["imported"])
        restore = json.loads(self.app(profile, "--preview-restore", kept["id"]))
        self.app(profile, "--scan", base)
        self.app(profile, "--restore", kept["id"], "--confirm", restore["confirmation"], success=False)
        self.assertEqual(recover_total(), 1650)
        restore = json.loads(self.app(profile, "--preview-restore", kept["id"]))
        self.app(profile, "--restore", kept["id"], "--confirm", restore["confirmation"])
        self.assertEqual(recover_total(), 450)
        self.assertEqual(self.enabled(profile, json.loads(snapshot.read_bytes())["providers"]), [])
        [other] = json.loads(self.app(profile, "--kept-histories"))
        self.assertTrue(other["imported"])
        self.app(profile, "--discard-kept", "--confirm", kept["id"], success=False)
        self.app(profile, "--discard-kept", "--confirm", other["id"])
        self.assertEqual(json.loads(self.app(profile, "--kept-histories")), [])
        self.assertEqual(state(old), original)

    def test_mac_cli_renders_30_observed_days_at_narrow_and_wide_sizes(self):
        self.app("macos", "--scan", HERE / "baseline/macos/inputs")
        source = self.root / "macos" / "snapshot.json"
        data = json.loads(source.read_bytes())
        history = next(item for item in data["providers"] if item["id"] == "codex")["history"]
        days = history["days"]
        self.assertEqual(len(days), 30)
        self.assertEqual(days[0]["date"][:10], "2025-12-17")
        self.assertEqual(days[-1]["date"][:10], "2026-01-15")
        self.assertEqual(sum(d["tokens"] for d in days), 1577)
        self.assertEqual(history["totalTokens"], 1577)
        for width in (40, 60, 76, 96, 160):
            with self.subTest(width=width):
                report = self.invoke("macos", [CLI, "--profile", "macos", "tokens", "--provider", "codex",
                                               "--width", str(width), "--no-color", "--snapshot", source])
                self.assertIn("1,577 tokens", report)
                self.assertIn("············▂···········▁··▁·█", report.splitlines())
                self.assertTrue(all(len(line) <= width for line in report.splitlines()))
                self.assertNotIn("\x1b", report)

    @staticmethod
    def codex_reading(day, minute, total, last):
        def counters(n):
            return {"input_tokens": n, "cached_input_tokens": 0, "output_tokens": 0}
        return json.dumps({"timestamp": f"2026-01-{day:02}T11:{minute:02}:00Z",
                           "type": "event_msg", "payload": {"type": "token_count", "info": {
                               "total_token_usage": counters(total),
                               "last_token_usage": counters(last)}}}) + "\n"

    if os.name == "posix" and os.geteuid() != 0:
        def test_unreadable_sources_preserve_good_files_and_recover(self):
            for profile in ("macos", "windows"):
                with self.subTest(profile=profile):
                    base = self.root / f"synthetic-{profile}"
                    folder = base / "codex"
                    folder.mkdir(parents=True)
                    blocked = folder / "a-inaccessible.jsonl"
                    readable = folder / "b-readable.jsonl"

                    def content(session, amount):
                        return (json.dumps({"type": "session_meta", "payload": {
                            "id": session, "model": "gpt-5.5"}}) + "\n"
                            + self.codex_reading(15, 7, amount, amount)).encode()

                    def status(files, unavailable, total, state):
                        [scan] = json.loads(self.app(profile, "--scan", base))
                        self.assertEqual(scan["files"], files)
                        self.assertEqual(scan["unavailable"], unavailable)
                        self.assertEqual(scan["incomplete"], bool(unavailable))
                        [row] = self.enabled(profile, json.loads((self.root / profile / "snapshot.json").read_bytes())["providers"])
                        usage = row["localUsage"]
                        self.assertEqual(usage["state"], state)
                        self.assertEqual(usage["totals"]["today"]["totalTokens"], total)
                        if profile == "macos":
                            self.assertEqual(row["history"]["state"], state)
                        if total:
                            report = self.invoke(profile, [CLI, "--profile", profile, "tokens",
                                                           "--provider", "codex"])
                            self.assertIn(f"{total:,} tokens", report)
                            self.assertEqual("partial" in report.lower(), bool(unavailable), report)

                    blocked.write_bytes(content("inaccessible", 500))
                    blocked.chmod(0)
                    try:
                        status(1, 1, 0, "unavailable")
                        readable.write_bytes(content("readable", 1200))
                        status(2, 1, 1200, "partial")
                        self.app(profile, "--recover")
                        status(2, 1, 1200, "partial")
                    finally:
                        blocked.chmod(0o600)
                    status(2, 0, 1700, "ready")
                    archived = folder / "archived"
                    archived.mkdir()
                    blocked.replace(archived / "moved.jsonl")
                    status(2, 0, 1700, "ready")
                    archived.chmod(0)
                    try:
                        status(1, 1, 1700, "partial")
                    finally:
                        archived.chmod(0o700)
                    status(2, 0, 1700, "ready")

    def test_sparse_copy_order_rotation_and_week_start(self):
        # Each scan runs in a fresh desktop process. A missing Monday in one
        # copy must not attribute Monday's activity to Thursday or count it twice.
        meta = '{"type":"session_meta","payload":{"id":"copy","model":"gpt-5.5"}}\n'
        prefix = meta + self.codex_reading(11, 5, 100, 100)
        middle = self.codex_reading(12, 6, 120, 20)
        end = self.codex_reading(15, 7, 150, 30)
        full, sparse = prefix + middle + end, prefix + end
        extra = self.codex_reading(15, 9, 175, 25)
        absent = json.loads(end)
        del absent["payload"]["info"]["last_token_usage"]
        without_delta = prefix + json.dumps(absent) + "\n"
        for profile in ("macos", "windows"):
            for index, (first, second) in enumerate(((full, sparse), (sparse, full),
                                                    (full, without_delta), (without_delta, full))):
                with self.subTest(profile=profile, first="full" if index % 2 == 0 else "sparse",
                                  last_present=index < 2):
                    previous = self.root
                    self.root = previous / f"copies-{profile}-{index}"
                    try:
                        folder = self.root / "logs" / "codex"
                        folder.mkdir(parents=True)
                        a, b = folder / "a.jsonl", folder / "b.jsonl"

                        def scan(total, today=None):
                            changes = json.loads(self.app(profile, "--scan", folder.parent, "--monday"))
                            data = json.loads((self.root / profile / "snapshot.json").read_bytes())
                            row = next(r for r in data["providers"] if r["id"] == "codex")
                            totals = row["localUsage"]["totals"]
                            self.assertEqual(totals["all-time"]["totalTokens"], total)
                            self.assertEqual(totals["week"]["totalTokens"], total - 100)
                            if today is not None:
                                self.assertEqual(totals["today"]["totalTokens"], today)
                            if profile == "macos":
                                history = row["history"]
                                self.assertEqual(history["totalTokens"], total)
                                if today is not None:
                                    self.assertEqual(history["days"][-1]["tokens"], today)
                            return changes

                        a.write_bytes(first.encode())
                        scan(150)
                        b.write_bytes(second.encode())
                        scan(150, 30)
                        a.replace(folder / "archived.jsonl")
                        a.write_bytes((sparse + extra).encode())
                        scan(175, 55)
                        with b.open("ab") as handle:
                            handle.write(extra.encode())
                        scan(175, 55)
                        self.assertTrue(all(r["parsedBytes"] == r["changed"] == 0
                                            for r in scan(175, 55)))
                        report = self.invoke(profile, [CLI, "--profile", profile, "tokens",
                                                       "--provider", "codex"])
                        self.assertIn("55 tokens", report)
                    finally:
                        self.root = previous

    def test_project_arrives_after_restart_without_new_usage(self):
        meta = '{"type":"session_meta","payload":{"id":"late-project","model":"gpt-5.5"}}\n'
        later = b'{"type":"turn_context","payload":{"cwd":"/synthetic/Auriga"}}\n'
        for profile in ("macos", "windows"):
            with self.subTest(profile=profile):
                logs = self.root / f"logs-{profile}"
                path = logs / "codex" / "late.jsonl"
                path.parent.mkdir(parents=True)
                path.write_bytes((meta + self.codex_reading(15, 7, 1200, 1200)).encode())
                self.app(profile, "--scan", logs)
                with path.open("ab") as handle:
                    handle.write(later)
                changed = json.loads(self.app(profile, "--scan", logs))[0]
                self.assertEqual(changed["parsedBytes"], len(later))
                data = self.root / profile
                self.assertNotIn("Auriga", (data / "snapshot.json").read_text(encoding="utf-8"))
                records = data / "records" / "codex.sqlite"
                db = sqlite3.connect(records.as_uri() + "?mode=ro", uri=True)
                try:
                    self.assertEqual(db.execute(
                        "SELECT coalesce(e.project_name,s.project_name), e.input+e.output "
                        "FROM events AS e JOIN sessions AS s ON e.session_id=s.id"
                    ).fetchall(), [("Auriga", 1200)])
                finally:
                    db.close()

    def test_recovery_after_new_activity_cannot_restore_a_stale_backup(self):
        for profile in ["macos", "windows"]:
            with self.subTest(profile=profile):
                original = self.root / ("old-" + profile)
                legacy(original, profile)
                before = state(original)
                digest = json.loads(self.app(profile, "--preview-migration", original))["confirmation"]
                self.app(profile, "--migrate", original, "--confirm", digest)
                logs = self.root / ("new-" + profile)
                (logs / "codex").mkdir(parents=True)
                counters = {"input_tokens": 100, "cached_input_tokens": 0, "output_tokens": 50}
                meta = {"type": "session_meta", "payload": {"id": "fresh-usage", "model": "gpt-5.5"}}
                event = {"type": "event_msg", "timestamp": "2026-01-15T11:59:59Z", "payload": {
                    "type": "token_count", "info": {"last_token_usage": counters, "total_token_usage": counters}}}
                (logs / "codex" / "fresh.jsonl").write_text(
                    json.dumps(meta) + "\n" + json.dumps(event) + "\n", encoding="utf-8")
                result = json.loads(self.app(profile, "--scan", logs))
                self.assertGreater(result[0]["changed"], 0)
                snapshot = (self.root / profile / "snapshot.json").read_bytes()
                self.app(profile, "--rollback", success=False)
                self.assertEqual((self.root / profile / "snapshot.json").read_bytes(), snapshot)
                recovered = json.loads(self.app(profile, "--recover"))
                self.assertEqual(len(recovered["providers"]), 2)
                codex = next(row for row in recovered["providers"] if row["id"] == "codex")
                self.assertEqual(codex["localUsage"]["totals"]["today"]["totalTokens"], 1350)
                self.assertEqual(before, state(original))

    def import_with_selection(self, profile, selected):
        import plistlib
        folder = self.root / ("input-" + profile)
        legacy(folder, profile)
        if profile == "macos":
            # Put an existing synthetic observation on Sunday, 2026-01-11.
            with sqlite3.connect(folder / "CodexMeter.sqlite") as db:
                db.execute("UPDATE usage_events SET occurred_at=1768132800 WHERE occurred_at=1768276860")
            db.close()
            (folder / "dev.codexmeter.CodexMeter.plist").write_bytes(plistlib.dumps(
                {"notchSelectedProviders": ",".join(selected), "weekStart": 1}))
        else:
            (folder / "settings.json").write_text(json.dumps(
                {"EnabledProviders": selected, "WeekStart": 0}), encoding="utf-8")
        original = state(folder)
        preview = json.loads(self.app(profile, "--preview-migration", folder))
        self.assertEqual(preview["settings"]["paused"], selected)
        self.app(profile, "--migrate", folder, "--confirm", preview["confirmation"])
        self.assertEqual(state(folder), original)
        return json.loads((self.root / profile / "snapshot.json").read_bytes())["providers"]

    def test_offline_publication_preserves_selected_providers_and_order(self):
        for name in ["macos", "windows"]:
            for selected in [[], ["copilot"], ["claude", "copilot", "codex"]]:
                with self.subTest(profile=name, selected=selected):
                    initial = self.root
                    self.root = initial / (name + "-" + str(len(selected)))
                    self.root.mkdir()
                    try:
                        published = self.import_with_selection(name, selected)
                        self.assertEqual([r["id"] for r in self.enabled(name, published)], selected)
                        doctor = self.invoke(name, [CLI, "--profile", name, "doctor"])
                        self.assertIn(f"Enabled providers {len(selected)}", doctor)
                        # The explicit read-only report is for recovery, including
                        # disconnected history. It must not replace the public file.
                        snapshot = self.root / name / "snapshot.json"
                        original = snapshot.read_bytes()
                        report = json.loads(self.app(name, "--recover"))
                        self.assertEqual({r["id"] for r in report["providers"]}, {"codex", "claude"})
                        self.assertEqual(snapshot.read_bytes(), original)
                        self.app(name, "--scan", HERE / "baseline/macos/inputs")
                        after = json.loads(snapshot.read_bytes())["providers"]
                        self.assertEqual([r["id"] for r in self.enabled(name, after)], selected)
                    finally:
                        self.root = initial

    def test_offline_recovery_applies_saved_week_without_writing_preferences(self):
        for profile in ["macos", "windows"]:
            with self.subTest(profile=profile):
                published = self.import_with_selection(profile, ["codex"])
                prefs = self.root / profile / "preferences.json"
                original = prefs.read_bytes()
                def week(rows):
                    return next(r for r in rows if r["id"] == "codex")["localUsage"]["totals"]["week"]["totalTokens"]
                def recover(*args):
                    return week(json.loads(self.app(profile, "--recover", *args))["providers"])
                expected = week(published)
                self.assertEqual(recover(), expected)
                self.assertEqual(recover("--sunday"), expected)
                self.assertLess(recover("--monday"), expected)
                self.assertEqual(prefs.read_bytes(), original)
                # A damaged preferences file must not lock users out of history.
                prefs.write_bytes(b"{")
                self.assertEqual(recover("--sunday"), expected)
                self.assertLess(recover(), expected)
                self.assertEqual(prefs.read_bytes(), b"{")

    def test_ring_palettes_roundtrip_and_rollback_keeps_subsequent_user_choice(self):
        import plistlib
        for profile in ["macos", "windows"]:
            with self.subTest(profile=profile):
                folder = self.root / ("ring-" + profile)
                legacy(folder, profile)
                if profile == "macos":
                    settings = folder / "dev.codexmeter.CodexMeter.plist"
                    settings.write_bytes(plistlib.dumps({
                        "notchRingColorMode": "gradient", "notchRingGradient": "spectrum",
                        "notchAccent": "purple", "notchAnimateGradient": True}))
                else:
                    settings = folder / "settings.json"
                    settings.write_text(json.dumps({
                        "RingColor": 2, "Gradient": "Spectrum", "Accent": "#9B7DFF",
                        "AnimateGradient": True}), encoding="utf-8")
                original = settings.read_bytes()
                preview = json.loads(self.app(profile, "--preview-migration", folder))
                self.app(profile, "--migrate", folder, "--confirm", preview["confirmation"])
                prefs = self.root / profile / "preferences.json"
                current = json.loads(prefs.read_bytes())
                self.assertEqual(current["style"], "Gradient")
                self.assertEqual(current["gradient"], "Spectrum")
                self.assertEqual(current["accent"], "Purple")
                self.assertTrue(current["animate_gradient"])
                current["gradient"] = "Ocean"
                prefs.write_text(json.dumps(current), encoding="utf-8")
                self.app(profile, "--rollback")
                after = json.loads(prefs.read_bytes())
                self.assertEqual(after["style"], "Usage")
                self.assertEqual(after["gradient"], "Ocean")
                self.assertEqual(after["accent"], "System")
                self.assertFalse(after["animate_gradient"])
                self.assertEqual(settings.read_bytes(), original)

    def test_cli_import_binds_reviewed_settings_and_reports_recovery_expiry(self):
        import plistlib
        for profile in ["macos", "windows"]:
            with self.subTest(profile=profile):
                folder = self.root / ("old-" + profile)
                legacy(folder, profile)
                if profile == "macos":
                    settings = folder / "dev.codexmeter.CodexMeter.plist"
                    settings.write_bytes(plistlib.dumps({"showEdgeNotch": False, "weekStart": 1}))
                else:
                    settings = folder / "settings.json"
                    settings.write_text(json.dumps({"Visibility": 2, "WeekStart": 0}), encoding="utf-8")
                original = settings.read_bytes()
                preview = json.loads(self.app(profile, "--preview-migration", folder))
                self.assertTrue(preview["settings"]["detected"])
                self.assertNotIn("confirmation", preview["settings"])
                settings.write_bytes(original + b" ")
                self.app(profile, "--migrate", folder, "--confirm", preview["confirmation"], success=False)
                self.assertFalse((self.root / profile / "records").exists())
                settings.write_bytes(original)
                self.app(profile, "--migrate", folder, "--confirm", preview["confirmation"])
                prefs = self.root / profile / "preferences.json"
                current = json.loads(prefs.read_bytes())
                self.assertTrue(all(current["monitors"][n]["paused"] for n in current["ordered"]))
                self.assertFalse(current["visible"])
                self.app(profile, "--rollback")
                self.assertTrue(json.loads(prefs.read_bytes())["visible"])
                self.assertEqual(json.loads(prefs.read_bytes())["ordered"], [])
                copies = json.loads(self.app(profile, "--recovery-copies"))
                self.assertEqual(len(copies), 1)
                self.assertEqual(copies[0]["expiresAt"]-copies[0]["createdAt"], 7*86400)
                self.assertFalse(copies[0]["pending"])
                self.assertNotIn("files", copies[0])
                self.assertEqual(settings.read_bytes(), original)

    def test_malformed_undo_never_moves_history_or_clears_cli_and_pending_is_readable(self):
        for profile in ["macos", "windows"]:
            with self.subTest(profile=profile):
                folder = self.root / ("old-" + profile)
                legacy(folder, profile)
                original = state(folder)
                preview = json.loads(self.app(profile, "--preview-migration", folder))
                self.app(profile, "--migrate", folder, "--confirm", preview["confirmation"])
                data = self.root / profile
                active = data / "records"
                prefs = data / "preferences.json"
                snapshot = data / "snapshot.json"
                undo = active / "previous-settings.json"
                good = undo.read_bytes()
                baseline = prefs.read_bytes(), snapshot.read_bytes(), state(active)
                for invalid in (b"{", b'{"changes":{"version":[0,1]},"muted":{}}',
                                b'{"changes":{"offset":[3.5,0.25]},"muted":{}}',
                                b'{"changes":{"visible":[false,"bad"]},"muted":{}}',
                                b'{"changes":{},"muted":{"unknown":[true,false]}}'):
                    undo.write_bytes(invalid)
                    self.app(profile, "--rollback", success=False)
                    self.assertTrue(active.is_dir())
                    self.assertEqual((prefs.read_bytes(), snapshot.read_bytes(), state(active)), baseline)
                    self.assertEqual(json.loads(self.app(profile, "--recovery-copies")), [])
                recovered = json.loads(self.app(profile, "--recover"))
                undo.write_bytes(good)
                self.app(profile, "--rollback")
                self.app(profile, "--recover", success=False)
                copy = json.loads(self.app(profile, "--recovery-copies"))[0]
                retired = data / copy["id"]
                marker = retired / ".coderim-reversion-v1.json"
                owner = json.loads(marker.read_bytes())
                owner["entry"]["pending"] = True
                marker.write_text(json.dumps(owner), encoding="utf-8")
                # Simulate a power loss between rename and preference reconciliation.
                prior = json.loads(baseline[0])
                prior["visible"] = False
                prefs.write_text(json.dumps(prior), encoding="utf-8")
                delta = retired / "records" / undo.name
                delta.write_bytes(b"{")
                inventory = {p.name: p.read_bytes() for p in delta.parent.iterdir()}
                self.app(profile, "--rollback", success=False)
                self.app(profile, "--finish-rollback", "--confirm", "wrong", success=False)
                self.assertEqual(json.loads(prefs.read_bytes()), prior)
                self.assertEqual(json.loads(self.app(profile, "--recover")), recovered)
                self.assertEqual(inventory, {p.name: p.read_bytes() for p in delta.parent.iterdir()})
                damaged = delta.parent / "codex.sqlite"
                damaged.write_bytes(b"replacement")
                self.app(profile, "--recover", success=False)
                self.app(profile, "--finish-rollback", "--confirm", copy["id"], success=False)
                damaged.write_bytes(inventory[damaged.name])
                self.app(profile, "--finish-rollback", "--confirm", copy["id"])
                self.assertFalse(json.loads(self.app(profile, "--recovery-copies"))[0]["pending"])
                self.assertFalse(json.loads(prefs.read_bytes())["visible"])
                self.assertEqual(json.loads(prefs.read_bytes())["ordered"], [])
                self.assertEqual(self.enabled(profile, json.loads(snapshot.read_bytes())["providers"]), [])
                self.assertEqual(delta.read_bytes(), b"{")
                self.assertNotIn(undo.name, json.loads(marker.read_bytes())["files"])
                self.assertFalse(active.exists())
                self.app(profile, "--recover", success=False)
                self.assertEqual(original, state(folder))

    def test_windows_cli_installs_and_removes_only_its_own_callbacks(self):
        config = self.root / "test config"
        config.mkdir()
        settings = config / "settings.json"
        original = {"statusLine": {"type": "command", "command": "custom-status"},
                    "hooks": {"SessionStart": [{"hooks": [{"type": "command", "command": "custom-start"}]}]},
                    "other": "preserve"}
        settings.write_text(json.dumps(original), encoding="utf-8")

        def cli(*args, success=True):
            env = self.environment(self.root / "preview")
            result = subprocess.run([CLI, "--profile", "windows", *args], env=env,
                                    capture_output=True, text=True, encoding="utf-8", timeout=15)
            self.assertEqual(result.returncode == 0, success, result.stderr)
            return json.loads(settings.read_text(encoding="utf-8"))

        self.assertEqual(cli("claude-connect", success=False), original)
        saved = cli("claude-connect", "--replace-statusline")
        self.assertIn("coderim-claude-bridge", saved["statusLine"]["command"])
        self.assertTrue(saved["statusLine"]["command"].endswith(" claude-status"))
        self.assertEqual(len(saved["hooks"]["SessionStart"]), 2)
        self.assertIn("claude-session-start", json.dumps(saved["hooks"]))
        self.assertEqual(cli("claude-connect"), saved)
        saved["laterEdit"] = "keep"
        settings.write_text(json.dumps(saved), encoding="utf-8")
        self.assertEqual(cli("claude-disconnect"), {**original, "laterEdit": "keep"})
        self.assertEqual(cli("claude-disconnect"), {**original, "laterEdit": "keep"})
        self.assertFalse((config / "settings.json.coderim-preview-state.json").exists())

    def test_claude_callbacks_keep_the_selected_preview_separate_from_stable(self):
        # Invoke only the known binaries under test, never shell commands
        # obtained from the settings file.
        config = self.root / "test config"
        config.mkdir()
        (config / ".claude.json").write_text(json.dumps({"oauthAccount": {
            "emailAddress": "fixture@example.invalid", "organizationUuid": "test-org",
            "accountUuid": "test-user"}}), encoding="utf-8")
        (config / ".credentials.json").write_text(json.dumps({"claudeAiOauth": {
            "accessToken": "synthetic-access", "refreshToken": "synthetic-refresh",
            "expiresAt": 2000000000000, "scopes": ["user:inference"]}}), encoding="utf-8")
        stable = self.root / "stable"
        stable.mkdir()
        marker = stable / "claude-limits.json"
        marker.write_bytes(b"unchanged")
        cli = [CLI, "--profile", "windows"]
        custom = self.root / "preview 한글"
        other = self.root / "other preview"
        payload = json.dumps({"session_id": "sample",
                              "rate_limits": {"five_hour": {"used_percentage": 53}}})

        def invoke(command, data=None, success=True):
            result = subprocess.run(command, input=payload, capture_output=True, text=True,
                                    encoding="utf-8", timeout=15, env=self.environment(data))
            self.assertEqual(result.returncode == 0, success, result.stderr)
            self.assertNotIn("synthetic-access", result.stdout + result.stderr)
            self.assertEqual(list(stable.iterdir()), [marker])
            self.assertEqual(marker.read_bytes(), b"unchanged")

        # No preview override in a shell that has 2.1.41 and a named profile.
        invoke(cli + ["claude-session-start"])
        invoke(cli + ["claude-status"])
        default = self.root / "local/CodeRim Preview/claude-limits.json"
        before = default.read_bytes()
        invoke(cli + ["claude-connect"], custom)
        tag = "--preview-registration=" + hashlib.sha256(str(custom).encode()).hexdigest().upper()
        settings = json.loads((config / "settings.json").read_bytes())
        self.assertTrue(settings["statusLine"]["command"].endswith(tag + " claude-status"))
        self.assertTrue(settings["hooks"]["SessionStart"][0]["hooks"][0]["command"]
                        .endswith(tag + " claude-session-start"))
        invoke([BRIDGE, tag, "claude-session-start"])
        invoke([BRIDGE, tag, "claude-status"], other)
        result = json.loads((custom / "claude-limits.json").read_bytes())
        self.assertEqual(result["rate_limits"]["five_hour"]["used_percentage"], 53)
        invoke(cli + ["claude-disconnect"])
        invoke([BRIDGE, tag, "claude-status"], other, success=False)
        self.assertEqual(default.read_bytes(), before)
        self.assertFalse(other.exists())

    def test_preview_cancel_confirm_recover_rollback(self):
        for profile in ["macos", "windows"]:
            with self.subTest(profile=profile):
                folder = self.root / ("old-" + profile)
                legacy(folder, profile)
                before = state(folder)
                preview = json.loads(self.app(profile, "--preview-migration", folder))
                self.assertTrue(all(c["before"] == c["after"] for c in preview["report"]["comparisons"]))
                self.app(profile, "--migrate", folder, "--confirm", "incorrect", success=False)
                active = self.root / profile / "records"
                self.assertFalse(active.exists())
                self.app(profile, "--migrate", folder, "--confirm", preview["confirmation"])
                self.tokens(profile)
                recovered = json.loads(self.app(profile, "--recover"))
                self.assertEqual(len(recovered["providers"]), 2)
                self.app(profile, "--rollback")
                self.assertFalse(active.exists())
                self.assertEqual(before, state(folder))
                self.assertFalse(self.enabled(profile, json.loads((self.root / profile / "snapshot.json").read_bytes())["providers"]))


if __name__ == "__main__":
    unittest.main()

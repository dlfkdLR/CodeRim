"""Check Windows 2.1.41 numeric history and companion data, optionally against a CLI."""
import datetime as dt
import json
from pathlib import Path
import re
import sqlite3
import subprocess
import sys
import tempfile
import unittest

HERE = Path(__file__).resolve().parent
SOURCE = HERE.parents[3] / "Windows/src/CodeRim.Core/Services/UsageRepository.cs"
RUNNER = []
NOW = dt.datetime(2026, 1, 15, 12, tzinfo=dt.timezone.utc)
TODAY = NOW.replace(hour=0)
STARTS = {
    "today": TODAY,
    "week": TODAY - dt.timedelta(days=TODAY.weekday()),
    "month": TODAY.replace(day=1),
    "all-time": dt.datetime(1970, 1, 1, tzinfo=dt.timezone.utc),
}


def fixture(name):
    return json.loads((HERE / name).read_text(encoding="utf-8"))


def schema(db):
    objects = db.execute("SELECT name, sql FROM sqlite_master WHERE sql IS NOT NULL")
    return {name: " ".join(ddl.split()) for name, ddl in objects}


class WindowsHistory(unittest.TestCase):
    def setUp(self):
        self.db = sqlite3.connect(":memory:")
        self.addCleanup(self.db.close)
        self.db.executescript((HERE / "usage.sql").read_text(encoding="utf-8"))
        self.snapshot = fixture("snapshot.json")

    def test_schema_matches_legacy(self):
        self.assertEqual(self.db.execute("PRAGMA integrity_check").fetchone(), ("ok",))
        self.assertEqual(self.db.execute("PRAGMA user_version").fetchone(), (2,))
        source = SOURCE.read_text(encoding="utf-8")
        self.assertIn("public const long SchemaVersion = 2;", source)
        block = re.search(r'"""\s*(PRAGMA journal_mode=WAL;.*?)"""', source, re.S)
        self.assertIsNotNone(block)
        legacy = sqlite3.connect(":memory:")
        self.addCleanup(legacy.close)
        legacy.executescript(block.group(1))
        self.assertEqual(schema(self.db), schema(legacy))

    def test_totals(self):
        self.assertEqual(dt.datetime.fromisoformat(self.snapshot["generatedAt"]), NOW)
        self.assertEqual(self.snapshot["schemaVersion"], 1)
        expected = {"codex": [1200, 1350, 1760, 1780], "claude": [206] * 4}
        for provider, totals in expected.items():
            local = next(p for p in self.snapshot["providers"] if p["id"] == provider)["localUsage"]
            self.assertEqual(local["scope"], "this-pc")
            self.assertEqual(local["timeZoneIdentifier"], "UTC")
            self.assertEqual(dt.datetime.fromisoformat(local["periodsAsOf"]), NOW)
            for (period, start), total in zip(STARTS.items(), totals):
                with self.subTest(provider=provider, period=period):
                    fresh, cached, output, written = self.db.execute(
                        """SELECT SUM(input), SUM(cached), SUM(output),
                                  CASE WHEN COUNT(written) = COUNT(*) THEN SUM(written) END
                           FROM events WHERE provider = ? AND time BETWEEN ? AND ?""",
                        (provider, int(start.timestamp()) * 1000, int(NOW.timestamp()) * 1000)
                    ).fetchone()
                    input_tokens = fresh + cached + (written or 0)
                    self.assertEqual(total, input_tokens + output)
                    self.assertEqual(local["totals"][period], {
                        "inputTokens": input_tokens, "cachedInputTokens": cached,
                        "outputTokens": output, "cacheWriteInputTokens": written,
                        "isZero": False, "totalTokens": total, "isValid": True,
                        "uncachedInputTokens": fresh,
                    })

    def test_relationships_and_partial_evidence(self):
        rows = self.db.execute
        self.assertEqual(rows("SELECT * FROM exclusions ORDER BY id").fetchall(),
                         [("codex", "cleared.codex"), ("codex", "cleared.image")])
        self.assertEqual(rows("SELECT * FROM cutoffs").fetchall(), [("codex", 1766966400000)])
        self.assertEqual(rows("SELECT id, count FROM attachments ORDER BY id").fetchall(),
                         [("image.a", 2), ("image.s", 3)])
        self.assertEqual(rows("SELECT id, parentId FROM session_links WHERE parentId IS NOT NULL").fetchall(),
                         [("session-s", "session-p")])
        self.assertEqual(rows("""SELECT e.id, project, projectId FROM events e
                                 JOIN repaired_events r USING (provider, id)""").fetchall(),
                         [("msg.s", "프로젝트", "project-s")])
        self.assertEqual(rows("SELECT id FROM events WHERE highContext = 1").fetchall(), [("turn.c",)])
        self.assertEqual(self.snapshot["providers"][1]["localUsage"]["state"], "partial")

    def test_cli_reference(self):
        usage = fixture("usage-today.json")
        self.assertEqual(usage["command"], "usage")
        self.assertEqual(usage["period"], "today")
        self.assertEqual([p["id"] for p in usage["providers"]], ["codex", "claude", "crof"])
        for current, original in zip(usage["providers"], self.snapshot["providers"]):
            self.assertNotIn("accountScope", current)
            self.assertNotIn("cachedLimits", current)
            self.assertNotIn("account", current["limits"])
            self.assertEqual(current["limits"]["windows"], original["limits"]["windows"])
            if current["localUsage"]:
                local = current["localUsage"]
                self.assertEqual(local["totals"], {"today": original["localUsage"]["totals"]["today"]})
                self.assertTrue(local["stale"])
                self.assertEqual(local["state"], "partial" if current["id"] == "claude" else "stale")


class WindowsCLI(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory(prefix="coderim-v1-")
        self.addCleanup(temp.cleanup)
        self.path = Path(temp.name) / "snapshot.json"
        self.raw = (HERE / "snapshot.json").read_bytes()
        self.path.write_bytes(self.raw)

    def read(self, *args, expected=0):
        result = subprocess.run([*RUNNER, *args, "--snapshot", str(self.path)],
                                capture_output=True, timeout=10)
        self.assertEqual(result.returncode, expected, result.stderr)
        self.assertFalse(result.stdout.startswith(b"\xef\xbb\xbf"))
        text = result.stdout.decode("utf-8")
        for private in ("fixture-scope", "fixture@example.invalid", "Reset credits", "Cursor"):
            self.assertNotIn(private, text)
        return text

    def test_all_fields_and_private_cache(self):
        actual = json.loads(self.read("usage", "--format", "json"))
        self.assertEqual(actual, fixture("usage-today.json"))
        self.assertEqual(self.raw, self.path.read_bytes())

    def test_usage_text(self):
        text = self.read("usage", "--period", "today")
        for fragment in ("This PC · stale", "This PC · partial · stale", "206 tokens",
                         "68% used · 32% left", "€ 23.45"):
            self.assertIn(fragment, text)

    def test_filter_and_totals(self):
        source = fixture("snapshot.json")
        for provider in source["providers"][:2]:
            for period in STARTS:
                with self.subTest(provider=provider["id"], period=period):
                    result = json.loads(self.read("tokens", "--provider", provider["id"],
                                                  "--period", period, "--format", "json"))
                    self.assertEqual(len(result["providers"]), 1)
                    item = result["providers"][0]
                    self.assertIsNone(item["limits"])
                    self.assertEqual(item["localUsage"]["totals"],
                                     {period: provider["localUsage"]["totals"][period]})
        limits = json.loads(self.read("limits", "--provider", "codex", "--format", "json"))
        self.assertIsNone(limits["providers"][0]["localUsage"])
        self.assertEqual(limits["providers"][0]["limits"]["headline"]["remainingPercent"], 32)

    def test_path_and_rejection(self):
        self.assertEqual(self.read("path").strip(), str(self.path))
        self.read("usage", "--provider", "cursor", expected=1)
        self.read("tokens", "--period", "year", expected=1)
        self.assertEqual(self.raw, self.path.read_bytes())
        self.path.unlink()
        self.read("usage", expected=1)
        self.path.write_bytes(b"{")
        self.read("limits", expected=1)
        self.path.write_bytes(self.raw.replace(b'"schemaVersion": 1', b'"schemaVersion": 2'))
        self.read("tokens", expected=1)


if __name__ == "__main__":
    RUNNER = sys.argv[1:]
    suite = unittest.defaultTestLoader.loadTestsFromTestCase(WindowsHistory)
    if RUNNER:
        suite.addTests(unittest.defaultTestLoader.loadTestsFromTestCase(WindowsCLI))
    result = unittest.TextTestRunner(verbosity=2).run(suite)
    sys.exit(0 if result.wasSuccessful() else 1)

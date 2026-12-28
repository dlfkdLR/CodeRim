"""Exercise the 2.1.41 Swift collector and real desktop CLI on isolated synthetic data.

Run with --swift PATH_TO_MAC_BASELINE --desktop PATH_TO_CODERIM_DESKTOP.
Neither program sees an installed home directory or an existing application DB.
"""
import argparse
import json
from pathlib import Path
import sqlite3
import subprocess
import tempfile
import unittest


NOW = "2026-01-15T12:00:00Z"
HEADER = {"type": "session_meta", "timestamp": "2026-01-15T03:00:00Z",
          "payload": {"id": "synthetic-session", "model": "gpt-5.6", "cwd": "/synthetic/alfa"}}


def counts(i, c, w, o):
    value = {"input_tokens": i, "cached_input_tokens": c, "output_tokens": o}
    if w is not None:
        value["cache_write_input_tokens"] = w
    return value


FIRST = counts(100, 30, 10, 5)
LAST = counts(20, 5, 0, 10)
SECOND = counts(120, 35, 10, 15)


def token(at, cumulative=FIRST, last=None):
    return {"type": "event_msg", "timestamp": at, "ordinal": 1 if last is None else 2,
            "payload": {"type": "token_count", "info": {
                "last_token_usage": last or cumulative, "total_token_usage": cumulative}}}


def line(value):
    return json.dumps(value, separators=(",", ":")) + "\n"


class Comparison(unittest.TestCase):
    def setUp(self):
        scratch = tempfile.TemporaryDirectory(prefix="coderim-precision-")
        self.addCleanup(scratch.cleanup)
        self.root = Path(scratch.name).resolve()
        home = self.root / "home"
        home.mkdir()
        self.dest = self.root / "preview"
        self.env = {"HOME": str(home), "USERPROFILE": str(home), "TMPDIR": str(self.root),
                    "TZ": "UTC", "LANG": "en_US.UTF-8", "PATH": "/usr/bin:/bin"}

    def reference(self, name, rows):
        base = self.root / name
        (base / "codex").mkdir(parents=True)
        (base / "claude").mkdir()
        (base / "codex/session.jsonl").write_text("".join(map(line, rows)))
        subprocess.run([SWIFT, base / "legacy"], cwd=self.root, env=self.env, timeout=30,
                       check=True, capture_output=True)
        legacy = base / "legacy/snapshot.json"
        return base, json.loads(legacy.read_text())["providers"][0]["localUsage"]

    def desktop(self, *args, dest=None, profile="macos", fail=False):
        env = dict(self.env, CODERIM_PREVIEW_DATA_DIR=str(dest or self.dest))
        result = subprocess.run([DESKTOP, *args, "--profile", profile, "--as-of", NOW,
                                 "--zone", "UTC"], cwd=self.root, env=env, text=True,
                                timeout=30, capture_output=True)
        if fail:
            self.assertNotEqual(result.returncode, 0)
            return result.stderr
        self.assertEqual(result.returncode, 0, result.stderr)
        return json.loads(result.stdout) if result.stdout.startswith(("{", "[")) else result.stdout

    def activate(self, base, legacy=None):
        source = base / "legacy"
        view = self.desktop("--preview-migration", source)
        first = view["report"]["comparisons"][0]
        self.assertEqual(first["before"], first["after"])
        summary = first["before"]["summary"]
        if legacy:
            for index, key in enumerate(("today", "week", "month", "all-time")):
                old = legacy["totals"][key]
                new = summary["totals"][index]
                self.assertEqual((new["input"], new["cached"], new["output"]),
                                 (old["inputTokens"], old["cachedInputTokens"], old["outputTokens"]))
            self.assertEqual(summary["quality"], "exact" if legacy["state"] == "ready" else "partial")
            self.assertEqual(summary["has_evidence"], not legacy["historyComplete"])
        self.desktop("--migrate", source, "--confirm", view["confirmation"])
        return summary

    def stored(self, sql, dest=None):
        db = (dest or self.dest) / "records/codex.sqlite"
        con = sqlite3.connect(db.as_uri() + "?mode=ro", uri=True)
        try:
            return con.execute(sql).fetchall()
        finally:
            con.close()

    def test_fractional_resume_matches_fresh_swift(self):
        prefix = [HEADER, token("2026-01-15T03:00:01.123900Z")]
        tail = token("2026-01-15T03:00:01.123950Z", SECOND, LAST)
        base, old = self.reference("swift-prefix", prefix)
        _, complete = self.reference("swift-full", [*prefix, tail])
        self.activate(base, old)
        path = base / "codex/session.jsonl"
        size = path.stat().st_size
        with path.open("a") as stream:
            stream.write(line(tail))
        scan = self.desktop("--scan", base)[0]
        self.assertEqual((scan["verifiedBytes"], scan["parsedBytes"], scan["changed"]),
                         (size, len(line(tail)), 1))
        self.assertEqual(self.stored("SELECT sum(input+output) FROM events"),
                         [(complete["totals"]["all-time"]["totalTokens"],)])
        self.assertEqual(self.stored("SELECT sub_ms_ns FROM events ORDER BY position"),
                         [(900000,), (950000,)])
        self.assertEqual(self.desktop("--scan", base)[0]["parsedBytes"], 0)
        self.assertIn("active history has changed", self.desktop("--rollback", fail=True))

    def test_pre_midnight_belongs_to_yesterday(self):
        header = dict(HEADER, timestamp="2026-01-14T23:59:58Z")
        base, old = self.reference("midnight", [header, token("2026-01-14T23:59:59.999900Z")])
        self.assertEqual(old["totals"]["today"]["totalTokens"], 0)
        self.activate(base, old)

    def check_partial_counter(self, counts_after):
        base, old = self.reference("partial", [HEADER, token("2026-01-15T03:00:01Z"),
                                   token("2026-01-15T03:00:02Z", counts_after, LAST)])
        self.assertEqual(old["state"], "partial")
        self.assertFalse(old["historyComplete"])
        self.activate(base, old)
        self.assertEqual(self.stored("SELECT count(*) FROM events"), [(1,)])
        self.assertEqual(self.desktop("--scan", base)[0]["parsedBytes"], 0)

    def test_decreasing_counter_without_evidence_table_rows(self):
        self.check_partial_counter(counts(100, 10, 20, 4))

    def test_partial_maxima_can_exceed_billable_split(self):
        self.check_partial_counter(counts(100, 0, 100, 4))

    def test_repeated_counter_enriches_unknown_price_component(self):
        prefix = [HEADER, token("2026-01-15T03:00:01Z", counts(100, 30, None, 5))]
        tail = token("2026-01-15T03:00:02Z", FIRST, FIRST)
        base, old = self.reference("metadata", prefix)
        _, complete = self.reference("full", [*prefix, tail])
        self.activate(base, old)
        with (base / "codex/session.jsonl").open("a") as stream:
            stream.write(line(tail))
        self.assertEqual(self.desktop("--scan", base)[0]["parsedBytes"], len(line(tail)))
        cold = self.root / "cold"
        self.desktop("--scan", base, dest=cold)
        sql = "SELECT id,input+output,written,model FROM events"
        self.assertEqual(self.stored(sql), self.stored(sql, cold))
        self.assertEqual([r[1:] for r in self.stored(sql)],
                         [(complete["totals"]["all-time"]["totalTokens"], 10, "gpt-5.6")])
        self.assertIn("active history has changed", self.desktop("--rollback", fail=True))

    def test_requested_analytics_backfill_replays_once(self):
        base, old = self.reference("backfill", [HEADER, token("2026-01-15T03:00:01Z")])
        db = sqlite3.connect(base / "legacy/CodexMeter.sqlite")
        try:
            db.executescript("UPDATE usage_events SET model=NULL,cache_write_input_tokens=NULL;"
                             "INSERT INTO analytics_backfill_sources SELECT source_path FROM parsing_state;")
        finally:
            db.close()
        summary = self.activate(base)
        self.assertEqual(summary["quality"], "exact")
        self.assertTrue(summary["has_evidence"])
        size = (base / "codex/session.jsonl").stat().st_size
        self.assertEqual(self.desktop("--scan", base)[0]["parsedBytes"], size)
        self.assertEqual(self.stored("SELECT model,written,input+output FROM events"),
                         [("gpt-5.6", 10, old["totals"]["all-time"]["totalTokens"])])
        self.assertEqual(self.stored("SELECT sum(backfill) FROM legacy_sources"), [(0,)])
        self.assertEqual(self.desktop("--scan", base)[0]["parsedBytes"], 0)

    def test_unchanged_prefix_can_still_revert(self):
        base, old = self.reference("principal", [HEADER, token("2026-01-15T03:00:01Z")])
        self.activate(base, old)
        before = self.stored("SELECT revision,history_revision FROM metadata")[0]
        self.desktop("--scan", base, profile="windows", fail=True)
        self.assertEqual(before, self.stored("SELECT revision,history_revision FROM metadata")[0])
        scan = self.desktop("--scan", base)[0]
        self.assertEqual((scan["changed"], scan["parsedBytes"]), (0, 0))
        self.assertGreater(scan["verifiedBytes"], 0)
        after = self.stored("SELECT revision,history_revision FROM metadata")[0]
        self.assertGreater(after[0], before[0])
        self.assertEqual(after[1], before[1])
        self.desktop("--rollback")
        self.assertFalse((self.dest / "records").exists())


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--swift", required=True, type=Path)
    parser.add_argument("--desktop", required=True, type=Path)
    args = parser.parse_args()
    SWIFT, DESKTOP = args.swift.resolve(strict=True), args.desktop.resolve(strict=True)
    unittest.main(argv=[__file__], verbosity=2)

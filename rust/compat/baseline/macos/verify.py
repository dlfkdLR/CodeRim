#!/usr/bin/env python3
"""Reproduce the 2.1.41 Mac schema and outputs using synthetic inputs only."""

import argparse
import contextlib
import hashlib
import json
import os
from pathlib import Path
import shutil
import sqlite3
import subprocess
import tempfile

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[3]
SOURCES = {"codex": "CodexMeter.sqlite", "claude": "Claude.sqlite"}
AS_OF = 1768478400  # 2026-01-15T12:00:00Z
TOTALS = {"codex": (1200, 1255, 1365, 1577), "claude": (189, 324, 324, 324)}


def require(condition, message):
    if not condition:
        raise ValueError(message)


def capture_sql(root, source):
    """Canonicalize transient path hashes, inodes and commit times, never event IDs."""
    db = root / "output" / SOURCES[source]
    with contextlib.closing(sqlite3.connect(f"{db.as_uri()}?mode=ro", uri=True)) as con:
        require(con.execute("PRAGMA user_version").fetchone() == (18,), "expected v18")
        schema = []
        data = []
        tables = []
        for kind, name, stmt in con.execute(
                "SELECT type, name, sql FROM sqlite_master WHERE sql IS NOT NULL "
                "ORDER BY type DESC, name"):
            if name == "claude_message_exclusions":
                data.append(stmt + ";")
            else:
                schema.append(stmt + ";")
            if kind == "table":
                tables.append(name)
        schema.append("PRAGMA user_version = 18;")
        # Keep activity keys, project IDs, relationships, counts and checkpoint
        # positions exactly as committed by Swift. Normalize machine-local fields.
        paths = {}
        for number, path in enumerate(sorted((root / source).glob("*.jsonl")), 1):
            digest = hashlib.sha256(str(path).encode()).hexdigest()
            stable = hashlib.sha256(f"/synthetic/{source}/{path.name}".encode()).hexdigest()
            paths[digest] = (stable, f"1:{number}")
            # Foundation standardizes /private/var/... to /var/... on macOS.
            alias = str(path).removeprefix("/private")
            paths[hashlib.sha256(alias.encode()).hexdigest()] = paths[digest]
        for table in tables:
            columns = [col[1] for col in con.execute(f"PRAGMA table_info({table})")]
            statements = []
            for row in con.execute(f"SELECT * FROM {table}"):
                values = dict(zip(columns, row))
                if "source_path" in values:
                    stable, inode = paths[values["source_path"]]
                    values["source_path"] = stable
                    if "file_identity" in values:
                        values["file_identity"] = inode
                        values["modification_time_ns"] = AS_OF * 10**9
                if table == "partial_evidence":
                    values["source"] = hashlib.sha256(f"gap-{source}-{values['position']}".encode()).hexdigest()
                if "updated_at" in values:
                    values["updated_at"] = float(AS_OF)
                fields = [con.execute("SELECT quote(?)", (v,)).fetchone()[0] for v in values.values()]
                statements.append(f"INSERT INTO {table} VALUES(" + ", ".join(fields) + ");")
            data.extend(sorted(statements))
        return "\n".join(schema) + "\n", "\n".join(data) + "\n"


def run_cli(binary, snapshot, args, expected=0):
    result = subprocess.run([binary, *args, "--snapshot", str(snapshot)],
                            env=dict(os.environ, TZ="UTC", LC_ALL="C"),
                            text=True, capture_output=True, timeout=10)
    require(result.returncode == expected, (args, result.returncode, result.stderr))
    if expected:
        require(not result.stdout and result.stderr.startswith("coderim:"), args)
    return result.stdout


def compare_file(name, content, capture):
    target = HERE / name
    if name.endswith(".json"):
        content = json.dumps(content, indent=2, ensure_ascii=False, sort_keys=True) + "\n"
    if capture:
        target.write_text(content, encoding="utf-8")
    else:
        require(target.read_text(encoding="utf-8") == content, f"drift in {name}")


def capture_reference(root, reference, cli, capture):
    for source in SOURCES:
        shutil.copytree(HERE / "inputs" / source, root / source)
    out = root / "output"
    subprocess.run([reference, out], check=True, timeout=60)
    schema, data = capture_sql(root, "codex")
    other, claude = capture_sql(root, "claude")
    require(schema == other, "Mac base schemas differ")
    compare_file("schema.sql", schema, capture)
    compare_file("codex.sql", data, capture)
    compare_file("claude.sql", claude, capture)
    compare_file("snapshot.json", json.loads((out / "snapshot.json").read_text()), capture)
    if cli:
        value = json.loads(run_cli(cli, out / "snapshot.json", ["usage", "--json"]))
        compare_file("cli.json", value, capture)


def verify_sql(source, db):
    with contextlib.closing(sqlite3.connect(db)) as con:
        for filename in ("schema.sql", source + ".sql"):
            con.executescript((HERE / filename).read_text())
        require(con.execute("PRAGMA integrity_check").fetchall() == [("ok",)], source)
        require(con.execute("PRAGMA user_version").fetchone() == (18,), source)
        metadata = dict(con.execute("SELECT key,value FROM app_metadata"))
        require(metadata == {"data_epoch": "5", "import_cutoff": "1766188800.0"}, metadata)
        times = (1768435200, 1768176000, 1767225600, 0)
        periods = ("today", "week", "month", "all-time")
        snapshot = json.loads((HERE / "snapshot.json").read_text())
        record = next(p for p in snapshot["providers"] if p["id"] == source)
        require(record["localUsage"]["historyComplete"] == (source == "claude"), source)
        for start, period, total in zip(times, periods, TOTALS[source]):
            tokens = record["localUsage"]["totals"][period]
            inputs, cached, outputs = con.execute(
                "SELECT sum(input_tokens),sum(cached_input_tokens),sum(output_tokens) "
                "FROM usage_events WHERE occurred_at BETWEEN ? AND ?", (start, AS_OF)).fetchone()
            require(inputs + outputs == total, (source, period, inputs, outputs, total))
            require(tokens == {"inputTokens": inputs, "cachedInputTokens": cached,
                               "outputTokens": outputs, "totalTokens": total}, tokens)
        require(con.execute("SELECT count(*) FROM session_metadata").fetchone() == (2,), source)
        if source == "codex":
            require(con.execute("SELECT count(*) FROM partial_evidence").fetchone() == (1,), source)
            require(con.execute("SELECT sum(image_attachment_count) FROM session_metadata").fetchone() == (1,), source)
        else:
            require(con.execute("SELECT count(*) FROM claude_message_exclusions").fetchone() == (1,), source)
            require(con.execute("SELECT count(*) FROM session_metadata WHERE parent_session_id IS NOT NULL").fetchone() == (1,), source)
            require(con.execute("SELECT sum(cache_write_input_tokens) FROM usage_events").fetchone() == (45,), source)
        print(f"PASS {source} v18 totals {TOTALS[source]}")


def verify_cli(cli, root):
    snapshot = HERE / "snapshot.json"
    expected = json.loads((HERE / "cli.json").read_text())
    for command in ("usage", "tokens", "limits"):
        result = json.loads(run_cli(cli, snapshot, [command, "--json", "--pretty"]))
        require(result == expected, f"unexpected {command} JSON")
    for source, totals in TOTALS.items():
        result = json.loads(run_cli(cli, snapshot, ["usage", "--provider", source, "--json"]))
        require(result == {**expected, "providers": [
            row for row in expected["providers"] if row["id"] == source]}, source)
        for period, total in zip(("today", "week", "month", "all-time"), totals):
            result = run_cli(cli, snapshot, ["tokens", "--period", period, "--provider", source, "--no-color"])
            require(f"{total} tokens" in result.replace(",", ""), (period, source, result))
    require(run_cli(cli, snapshot, ["path"]).strip() == str(snapshot), "path")
    run_cli(cli, snapshot, ["tokens", "--period", "year"], 64)
    run_cli(cli, root / "missing", ["usage"], 69)
    print("PASS Mac v1 CLI JSON, filters, four periods, path, invalid options and missing snapshot")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--reference", type=Path, help="mac-baseline from build-reference.sh")
    parser.add_argument("--cli", type=Path, help="Mac CLI executable to compare with captured output")
    parser.add_argument("--capture", action="store_true", help="rewrite goldens from the 2.1.41 reference")
    parser.add_argument("--output", type=Path, help="create a new synthetic pair of DBs in this new directory")
    args = parser.parse_args()
    if args.capture and not (args.reference and args.cli):
        parser.error("--capture needs both the reference executable and the original CLI")
    with tempfile.TemporaryDirectory(prefix="coderim-legacy-") as tmp:
        root = Path(tmp).resolve()
        if args.reference:
            capture_reference(root, args.reference.resolve(), args.cli, args.capture)
        dest = root / "dbs" if not args.output else args.output
        dest.mkdir(mode=0o700, exist_ok=False)
        for source, name in SOURCES.items():
            verify_sql(source, dest / name)
        if args.cli:
            verify_cli(args.cli, root)


if __name__ == "__main__":
    main()

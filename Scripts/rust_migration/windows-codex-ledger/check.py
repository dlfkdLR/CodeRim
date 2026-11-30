"""Compare complete Codex file reads and persisted rows across actual product builds."""
import argparse
from contextlib import closing, contextmanager
import datetime as dt
import hashlib
import json
import os
from pathlib import Path
import platform
import sqlite3
import statistics
import subprocess
import tempfile

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
REF = "14c332b30fd35cd266b40a4f9384b4b065b63707"


def sha(value):
    return hashlib.sha256(value).hexdigest()


def encode(value):
    return json.dumps(value, sort_keys=True, separators=(",", ":")).encode()


def revision(root):
    return subprocess.check_output(["git", "-C", root, "rev-parse", "HEAD"], text=True).strip()


def fixtures(folder, now):
    lengths = {}
    for i in range(12):
        # The current date keeps the upgrade data within the repository's retention window.
        date = now if i >= 6 else dt.datetime(1969, 12, 31, 23, 59, 59, tzinfo=dt.timezone.utc)
        at = date.isoformat()
        meta = {"id": f"ledger-{i}", "cwd": f"/example/project-{i}", "model": "gpt-5"}
        if i % 3:
            meta["parent_thread_id"] = "parent"
        if i % 3 == 2:
            meta["subagent_history_start_ordinal"] = 3
        rows = [dict(type="session_meta", timestamp=at, payload=meta)]
        for ordinal in range(1, 9):
            if ordinal == 3:
                rows.append(dict(type="response_item", ordinal=ordinal, timestamp=at, payload=dict(
                    type="message", role="user", content=[dict(type="input_image", image_url="synthetic")])))
            if ordinal == 4:
                rows.append(dict(type="event_msg", ordinal=ordinal, timestamp=at, payload=dict(
                    type="task_started", started_at=int(date.timestamp()))))
            if ordinal == 6:
                rows.append(dict(type="session_meta", timestamp=at, payload={"id": "repeated-header"}))
            size = 272001 if i % 2 else 11
            total = dict(input_tokens=ordinal*size, cached_input_tokens=ordinal, output_tokens=ordinal)
            last = dict(input_tokens=size, cached_input_tokens=1, output_tokens=1)
            record = dict(type="event_msg", ordinal=ordinal, timestamp=at, payload=dict(type="token_count",
                          info=dict(last_token_usage=last, total_token_usage=total)))
            rows.append(record)
            if ordinal == 5:
                rows.append({**record, "payload": dict(type="token_count", info=dict(
                    total_token_usage=total, last_token_usage={**last, "cache_write_input_tokens": 2}))})
            if ordinal == 8:
                rows.append({**record, "payload": dict(type="token_count", info=dict(
                    total_token_usage={**total, "cached_input_tokens": ordinal+1}, last_token_usage=last))})
        name = f"rollout-ledger-{i}.jsonl"
        lines = [encode(row) + b"\n" for row in rows]
        (folder / name).write_bytes(b"".join(lines))
        lengths[name] = sum(map(len, lines[:5]))
    return lengths


@contextmanager
def driver(binary, folder, env, database=None):
    command = ["dotnet", binary, folder]
    if database is not None:
        command.append(database)
    with subprocess.Popen(command, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, env=env) as child:
        def read(name, budget=-1, limit=200, strict=False, times=1):
            request = dict(name=name, strict=strict, limit=limit, budget=budget, times=times)
            child.stdin.write(json.dumps(request) + "\n")
            child.stdin.flush()
            result = json.loads(child.stdout.readline())
            metrics = {k: result.pop(k) / times for k in ("micros", "allocations", "cpu")}
            return result, metrics
        try:
            yield read
        finally:
            child.stdin.close()
            if child.wait(timeout=30) != 0:
                raise RuntimeError(f"Fixture driver failed: {binary}")


def stored(path):
    with closing(sqlite3.connect(path)) as db:
        assert db.execute("PRAGMA integrity_check").fetchall() == [("ok",)]
        tables = db.execute("SELECT name FROM sqlite_master WHERE type='table' ORDER BY name").fetchall()
        rows = {}
        for (name,) in tables:
            values = db.execute('SELECT * FROM "' + name.replace('"', '""') + '"').fetchall()
            rows[name] = dict(count=len(values), sha256=sha(encode(sorted(values, key=encode))))
        return rows


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--reference-source", type=Path, required=True)
    parser.add_argument("--library", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    reference = args.reference_source.resolve(strict=True)
    library = args.library.resolve(strict=True)
    assert revision(reference) == REF
    env = {**os.environ, "DOTNET_CLI_TELEMETRY_OPTOUT": "1", "DOTNET_TieredCompilation": "0"}
    now = dt.datetime.now(dt.timezone.utc).replace(microsecond=500000) - dt.timedelta(minutes=5)
    output = dict(reference=REF, candidate=revision(ROOT), arch=platform.machine(), librarySha256=sha(library.read_bytes()),
                  fixtureTime=now.isoformat(), stateSha256={}, timings={}, sqlite=[])
    with tempfile.TemporaryDirectory() as temp:
        folder = Path(temp)
        inputs = fixtures(folder, now)
        binaries = {}
        for name, source in [("release", reference), ("managed", ROOT), ("rust", ROOT)]:
            stage = folder / name
            cmd = ["dotnet", "build", HERE / "Import.csproj", "-c", "Release", "--artifacts-path", stage,
                   f"-p:CodeRimSource={source}"]
            if name == "rust":
                cmd += ["-p:CodeRimRustAccounting=true", f"-p:CodeRimRustAccountingLibrary={library}"]
            subprocess.run(cmd, env=env, check=True)
            binaries[name] = stage / "bin" / "Import" / "release" / "CodeRim.Core.Tests.dll"
        expected = None
        for name, binary in binaries.items():
            with driver(binary, folder, env) as read:
                readings = [read(file, budget, limit, strict)[0] for file, prefix in inputs.items()
                            for budget in (-1, prefix, prefix-1) for limit in (2, 200) for strict in (False, True)]
                if expected is not None:
                    assert readings == expected, name
                expected = readings
                output["stateSha256"][name] = sha(encode(readings))
        output["statesPerBuild"] = len(expected)
        output["counts"] = {key: sum(row[key] for row in expected) for key in
                            ("checks", "high", "standard", "corrected", "withWrites", "resourceLimitReached")}
        assert all(output["counts"].values()), output["counts"]
        sample = "rollout-ledger-7.jsonl"
        samples = {k: [] for k in binaries}
        for shift in range(len(binaries)):
            labels = list(binaries)
            for label in labels[shift:] + labels[:shift]:
                with driver(binaries[label], folder, env) as read:
                    read(sample, times=12)
                    samples[label].extend(read(sample, times=40)[1] for _ in range(3))
        for label, measures in samples.items():
            output["timings"][label] = {key: statistics.median(row[key] for row in measures) for key in measures[0]}
        for idx, plan in enumerate([("release", "release", "release"), ("release", "rust", "release"),
                                    ("managed", "rust", "managed")]):
            database = folder / f"history-{idx}.sqlite"
            history = []
            for stage, label in enumerate(plan):
                with driver(binaries[label], folder, env, database) as read:
                    for file in ("rollout-ledger-6.jsonl", sample, "rollout-ledger-8.jsonl"):
                        result, _ = read(file, budget=inputs[file] if stage == 0 else -1)
                        assert result["err"] is None, (label, result["err"])
                        history.append(stored(database))
            if output["sqlite"]:
                assert output["sqlite"][0]["snapshots"] == history, plan
            assert history[-1]["events"]["count"] > 0 and history[-1]["attachments"]["count"] > 0
            output["sqlite"].append(dict(order=plan, snapshots=history))
    args.output.write_text(json.dumps(output, indent=2) + "\n", encoding="utf-8")


if __name__ == "__main__":
    main()

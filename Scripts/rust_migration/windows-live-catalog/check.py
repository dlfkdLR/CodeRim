"""Exercise the activity catalogue against isolated thread and desktop metadata."""
import argparse
import hashlib
import json
import sqlite3
import statistics
import subprocess
import tempfile
import uuid
from contextlib import closing
from pathlib import Path


def write_fixture(state, desktop):
    scenarios = []
    with closing(sqlite3.connect(state)) as db, closing(sqlite3.connect(desktop)) as titles:
        db.execute("CREATE TABLE threads(id TEXT PRIMARY KEY,title,cwd,name,agent_nickname,source,project_id)")
        db.execute("CREATE TABLE projects(id TEXT PRIMARY KEY,name)")
        db.execute("INSERT INTO projects VALUES('project','Fixture project')")
        titles.execute("CREATE TABLE local_thread_catalog(host_id,thread_id,display_title,source_updated_at)")
        titles.execute("CREATE INDEX ordered_titles ON local_thread_catalog(host_id,thread_id,source_updated_at)")

        def thread_id(name):
            return str(uuid.uuid5(uuid.NAMESPACE_DNS, "coderim-catalog-fixture-" + name))

        def add(key, parent=None, metadata=None, title=None):
            source = metadata
            if parent is not None:
                source = json.dumps({"subagent": {"thread_spawn": {"parent_thread_id": parent, "agent_nickname": "Fixture agent"}}})
            db.execute("INSERT INTO threads VALUES(?,?,?,?,?,?,?)",
                       (key, title, "C:\\Fixture", None, None, source, "project"))

        for label, depth, width in [("single", 1, 1), ("flat", 1, 128), ("chain", 64, 1), ("broad", 16, 128)]:
            previous = []
            for level in range(depth):
                batch = [thread_id(f"{label}-{level}-{index}") for index in range(width)]
                for i, key in enumerate(batch):
                    parent = (previous[i].upper() if i % 2 else previous[i]) if previous else None
                    add(key, parent, title=f"{label} title {level}/{i}")
                    if i % 5 == 0:
                        titles.execute("INSERT INTO local_thread_catalog VALUES('local',?,?,1)", (key.upper(), "Desktop " + key))
                        titles.execute("INSERT INTO local_thread_catalog VALUES('remote',?,?,2)", (key, "Other host"))
                previous = batch
            scenarios.append({"Name": label, "Ids": previous})
        repeated = scenarios[-1]["Ids"] * 5
        scenarios.append({"Name": "repeated", "Ids": repeated})

        cycle = [thread_id("cycle-" + str(i)) for i in range(32)]
        for i, key in enumerate(cycle):
            add(key, cycle[(i + 1) % len(cycle)], title="Cycle")
        missing = thread_id("missing")
        leaves = [thread_id("missing-" + str(i)) for i in range(32)]
        for i, key in enumerate(leaves):
            add(key, missing if i % 2 else missing.upper())
        scenarios.extend([{"Name": "cycle", "Ids": cycle}, {"Name": "missing-parent-spelling", "Ids": leaves}])
        root = thread_id("forms-parent")
        add(root, title="Known parent")
        good = json.dumps({"subagent": {"thread_spawn": {"parent_thread_id": root}}})
        malformed = ["", None, "[]", "{}", good, good.replace("subagent", "sub\\u0061gent"),
                     '{"subagent":null,' + good[1:], '[{"thread_spawn":{"parent_thread_id":"' + root + '"}}]',
                     good.replace('"' + root + '"', '"\\ud800"'), good + "0", " " * 550 + good,
                     json.dumps({"subagent": {"thread_spawn": {"parent_thread_id": root, "agent_nickname": " 한글😀 "}}})]
        forms = []
        for i, data in enumerate(malformed):
            key = thread_id("form-" + str(i))
            add(key, metadata=data)
            forms.append(key)
        scenarios.append({"Name": "stored-forms", "Ids": forms})
        scenarios.append({"Name": "canceled", "Ids": leaves, "Canceled": True})
        db.commit()
        titles.commit()
    return scenarios


def observe(command):
    errors = []
    try:
        result = subprocess.run(command, capture_output=True, timeout=120)
        output = result.stdout
        if result.returncode:
            errors.append(f"exit {result.returncode}")
    except subprocess.TimeoutExpired as timeout:
        output = timeout.stdout or b""
        errors.append("timed out")
    except OSError as error:
        return [], [str(error)]

    rows = []
    for number, line in enumerate(output.splitlines(), 1):
        try:
            rows.append(json.loads(line))
        except (ValueError, UnicodeError):
            errors.append(f"invalid JSON on stdout line {number}")
    return rows, errors


def summarize(scenarios, samples):
    results = {}
    regression = {}
    assert set(samples) == {"public", "candidate"}
    for side, modes in samples.items():
        assert set(modes) == {"cold", "after-history"}, side
        observations = {}
        regression[side] = {}
        for mode, rows in modes.items():
            assert len(rows) == len(scenarios) * 5
            for scenario in scenarios:
                name = scenario["Name"]
                entries = [row for row in rows if row["Name"] == name]
                unique = {(row["digest"], row["error"], row["matched"], row["parents"]) for row in entries}
                assert [row["repetition"] for row in entries] == list(range(5)), (side, mode, name, entries)
                assert len(unique) == 1, (side, mode, name, entries)
                digest, error, matches, parents = unique.pop()
                assert (error is not None) == bool(scenario.get("Canceled")), (side, mode, name)
                if name in ("single", "flat", "chain", "broad", "cycle", "missing-parent-spelling", "repeated"):
                    assert matches == len(scenario["Ids"]), (side, mode, name, entries)
                if name in ("broad", "missing-parent-spelling", "chain", "repeated"):
                    assert parents == len(scenario["Ids"]), (side, mode, name, entries)
                if name == "cycle":
                    assert parents == 0
                expected_bridge = side == "candidate" and mode == "after-history"
                assert all(row["loaded"] is expected_bridge for row in entries), (side, mode, name)
                key = name + "-" + mode
                regression[side][key] = [digest, error, matches, parents]
                observations[key] = {"firstUs": entries[0]["elapsedUs"], "firstBytes": entries[0]["allocated"],
                                     "repeatUs": statistics.median(v["elapsedUs"] for v in entries[1:]),
                                     "repeatBytes": statistics.median(v["allocated"] for v in entries[1:]),
                                     "bridgeLoaded": entries[0]["loaded"]}
        results[side] = observations
    assert regression["candidate"] == regression["public"], regression
    return {"checks": regression["candidate"], "cost": results}


def run():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--reference-source", type=Path, required=True)
    parser.add_argument("--library", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    here = Path(__file__).resolve().parent
    with tempfile.TemporaryDirectory(prefix="coderim-live-catalog-") as tmp:
        work = Path(tmp).resolve()
        state, desktop = work / "state.sqlite", work / "desktop.sqlite"
        scenarios = write_fixture(state, desktop)
        before = [hashlib.sha256(db.read_bytes()).hexdigest() for db in (state, desktop)]
        inputs = work / "requests.jsonl"
        inputs.write_text("".join(json.dumps(row) + "\n" for row in scenarios), encoding="utf-8")
        samples = {}
        errors = {}
        report = {"completed": False, "samples": samples, "errors": errors, "databaseHashes": before}
        try:
            for side, source in [("public", args.reference_source.resolve()), ("candidate", here.parents[2])]:
                out = work / side
                cmd = ["dotnet", "build", here / "Catalog.csproj", "-c", "Release", "-m:1",
                       "--artifacts-path", work / (side + "-build"), "-o", out,
                       "-p:CoreProject=" + str(source / "Windows/src/CodeRim.Core/CodeRim.Core.csproj")]
                if side == "candidate":
                    cmd.extend(["-p:CodeRimRustAccounting=true", "-p:CodeRimRustAccountingLibrary=" + str(args.library.resolve())])
                samples[side] = {}
                try:
                    subprocess.run(cmd, check=True, timeout=180)
                except (OSError, subprocess.SubprocessError) as error:
                    errors[side + "/build"] = str(error)
                    continue
                for mode in ["cold", "after-history"]:
                    args_run = ["dotnet", out / "Catalog.dll", state, desktop, inputs]
                    if mode == "after-history":
                        args_run.append("--after-history")
                    rows, issues = observe(args_run)
                    samples[side][mode] = rows
                    if issues:
                        errors[f"{side}/{mode}"] = issues
            if errors:
                raise RuntimeError(f"Activity catalogue measurements were incomplete: {errors}")
            # Check both builds after collecting them, including when the release produces inconsistent rows.
            result = summarize(scenarios, samples)
            after = [hashlib.sha256(db.read_bytes()).hexdigest() for db in (state, desktop)]
            assert before == after, (before, after)
            report = {"completed": True, **result, "databaseHashes": before}
        finally:
            if not report["completed"]:
                report["databaseHashesAfterFailure"] = [
                    hashlib.sha256(db.read_bytes()).hexdigest() if db.is_file() else None for db in (state, desktop)
                ]
            args.output.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")


if __name__ == "__main__":
    run()

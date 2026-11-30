"""Compare stored event keys and reopen an actual usage database across the three builds."""

import datetime as dt
import hashlib
import json
import sqlite3
import subprocess


def compare(binaries, directory, env):
    def run(side, *args):
        return json.loads(subprocess.check_output(["dotnet", binaries[side], *args], env=env))

    times = {side: [] for side in binaries}
    shapes = None
    checksums = None
    for start in range(len(binaries)):
        sides = list(binaries)
        for side in sides[start:] + sides[:start]:
            current = run(side, "--event-keys")
            assert shapes is None or shapes == current["shapes"], (side, "event key or culture changed")
            shapes = current["shapes"]
            folds = [(x["label"], x["calls"], x["checksum"]) for x in current["costs"]]
            assert checksums is None or checksums == folds
            checksums = folds
            times[side].append(current["costs"])

    date = dt.datetime.now(dt.timezone.utc).replace(microsecond=0) - dt.timedelta(minutes=5)
    rows = []
    elapsed = 0
    for i in range(32):
        elapsed += 10 + i
        def usage(a, b, c): return dict(input_tokens=a, cached_input_tokens=b, output_tokens=c)
        record = dict(type="event_msg", timestamp=(date + dt.timedelta(seconds=i)).isoformat(), ordinal=i,
                      payload=dict(type="token_count", info=dict(last_token_usage=usage(10 + i, 1, 2),
                                  total_token_usage=usage(elapsed, i + 1, 2 * (i + 1)))))
        rows.append(json.dumps(record, separators=(",", ":")))
    header = '{"type":"session_meta","payload":{"id":"copied-session"}}'
    def write(path, count):
        path.write_text("\n".join([header, *rows[:count], ""]), encoding="utf8")

    plans = [["public", "candidate", "public"], ["candidate", "public", "candidate"]]
    if "previous" in binaries:
        plans.append(["previous", "candidate", "previous"])
    receipts = []
    reference = None
    for i, plan in enumerate(plans):
        root = directory / ("key-journey-" + str(i))
        root.mkdir()
        logs = root / "logs"
        logs.mkdir()
        database = root / "usage.sqlite"
        notes = []
        for side, count in zip(plan, [17, 32, 32]):
            write(logs / "rollout-1.jsonl", count)
            if count == 32:
                write(logs / "copy.jsonl", 17)
            result = run(side, "--event-key-import", logs, database)
            with sqlite3.connect(database) as db:
                stored = db.execute("SELECT * FROM events ORDER BY provider,id").fetchall()
                ids = [r[0] for r in db.execute("SELECT id FROM events ORDER BY id")]
                assert db.execute("PRAGMA integrity_check").fetchone() == ("ok",)
            assert len(ids) == count and len(set(ids)) == count
            assert sorted(set(result["input"])) == ids == sorted(result["stored"])
            digest = hashlib.sha256(json.dumps(stored, ensure_ascii=False, separators=(",", ":")).encode()).hexdigest()
            notes.append(dict(count=count, digest=digest))
        assert notes[1] == notes[2] and (reference is None or notes == reference)
        reference = notes
        receipts.append(dict(versions=plan, persisted=notes))
    return dict(cultures=shapes, timing=times, storage=receipts)

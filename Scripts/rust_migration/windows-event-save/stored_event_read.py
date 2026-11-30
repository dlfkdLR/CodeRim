"""Reopen public SQLite histories through the real reader, including restored noncanonical rows."""
from contextlib import closing
import hashlib
import json
import shutil
import sqlite3
import subprocess


def histories(encoding):
    for n in (0, 1, 15, 16, 17, 128):
        yield f"count-{n}", n, [], False
    # All mutations hit row 25 or later unless the date changes its sort position.
    for column in ("id", "time", "input", "cached", "output", "model", "project", "session", "projectId"):
        yield "null-" + column, 64, [(column, None)], True
    for name, value in (("earliest", -62135596800000), ("latest", 253402300799999),
                        ("too-early-blob", "-62135596800001".encode(encoding)), ("too-late", 253402300800000),
                        ("fraction", 167.875), ("text", "123xyz")):
        yield "time-" + name, 64, [("time", value)], name in ("too-early-blob", "too-late")
    if encoding == "UTF-16le":
        # ASCII decimal bytes stored as a BLOB in a UTF-16 database coerce to 0.
        yield "time-ascii-blob", 64, [("time", b"-62135596800001")], False
    for index, (column, value) in enumerate((
            ("written", None), ("written", -(2**63)), ("highContext", 13), ("highContext", "1a"),
            ("model", b"\xffx\x00\xc0"), ("model", "prefix\x00suffix"), ("project", "🛰️" * 840),
            ("session", ""), ("projectId", 34.125), ("input", b"-18"), ("output", "145tail"))):
        yield f"storage-{index}-{column}", 64, [(column, value)], False
    yield "wrap-input", 64, [("input", 2**63 - 1), ("cached", 12), ("written", 27)], False
    yield "first-error", 64, [("time", 253402300800000), ("model", None)], True
    yield "future-schema", 128, [], False


def sample_db(path, encoding):
    with closing(sqlite3.connect(path)) as db:
        db.execute("PRAGMA encoding='" + encoding + "'")
        # A restored schema can be missing NOT NULL and affinity constraints.
        db.execute("CREATE TABLE events(provider,id,time,input,cached,output,written,model,project,session,projectId,highContext,PRIMARY KEY(provider,id))")
        db.commit()


def compare_stored_event_reads(work, bins):
    paths, expected = [], {}
    for encoding in ("UTF-8", "UTF-16le"):
        seed = work / ("history-seed-" + encoding + ".sqlite")
        sample_db(seed, encoding)
        seed_manifest = work / "reader-seed.txt"
        seed_manifest.write_text(str(seed) + "\n", encoding="utf-8")
        subprocess.run(["dotnet", bins["release"], seed_manifest, "stored-event-reads"], check=True, capture_output=True)
        for name, n, changes, error in histories(encoding):
            path = work / (encoding + "-" + name + ".sqlite")
            shutil.copyfile(seed, path)
            paths.append(path)
            expected[path.stem] = (n, error)
            with closing(sqlite3.connect(path)) as db, db:
                # Overlapping eight-slot keys, empty strings, exact width and
                # over-wide text recur across rows on both sides of the cutoff.
                labels = ["m", "", "a" * 4095, "b" * 4096, "c" * 4097, "a0", "i0",
                          "e\u0301", "é", "key\x00end", b"\xffxy", "\ufffdxy"]
                for i in range(n):
                    db.execute("INSERT INTO events VALUES(?,?,?,?,?,?,?,?,?,?,?,?)",
                               ("codex", f"k{i:04d}", 101 + i // 2, i, 2, 3, None if i % 4 else 7,
                                labels[i % len(labels)], labels[(i // 4) % len(labels)],
                                str(i % 8), "project-" + str(i % 3), (None, 0, 1, -1)[i % 4]))
                    if i % 7 == 0:
                        db.execute("INSERT INTO repaired_events VALUES(?,?,?)", ("codex", f"k{i:04d}", 100 + i))
                for column, value in changes:
                    db.execute(f"UPDATE events SET {column}=? WHERE id='k0024'", (value,))
                if name == "future-schema":
                    db.execute("PRAGMA user_version=82")
    manifest = work / "stored-event-files.txt"
    manifest.write_text("".join(str(p.resolve()) + "\n" for p in paths), encoding="utf-8")
    outcomes = {}
    for mode, exe in bins.items():
        lines = subprocess.check_output(["dotnet", exe, manifest, "stored-event-reads"], timeout=90).splitlines()
        assert len(lines) == len(paths)
        outcomes[mode] = {}
        for path, raw in zip(paths, lines):
            rows = json.loads(raw)
            n, error = expected[path.stem]
            assert (isinstance(rows, dict) if error else isinstance(rows, list) and len(rows) == n), path.stem
            if path.stem.endswith("time-ascii-blob"):
                changed = next(r["row"] for r in rows if r["row"]["EventKey"] == "k0024")
                assert changed["OccurredAt"] == "1970-01-01T00:00:00+00:00"
            outcomes[mode][path.stem] = hashlib.sha256(raw).hexdigest()
    assert all(side == outcomes["release"] for side in outcomes.values())
    for path in paths:
        with closing(sqlite3.connect(path)) as db:
            assert db.execute("PRAGMA integrity_check").fetchone() == ("ok",)
    return outcomes["release"]

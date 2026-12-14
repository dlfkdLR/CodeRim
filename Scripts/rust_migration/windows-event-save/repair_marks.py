"""Compare durable repair flags, repeated ticks, trigger ordering and rollback."""
from contextlib import closing
import hashlib
import json
import sqlite3
import statistics
from session_writer import compare_encodings, invoke


def compare_repair_marks(work, bins, contents):
    def compare(provider, encoding):
        cases = {}
        for mode in ("merge", "rebuild", "abort"):
            sides = []
            for label, binary in bins.items():
                reader = bins["rust" if label == "release" else "release"]
                path = work / f"repair-{encoding}-{mode}-{label}.db"
                with closing(sqlite3.connect(path)) as db, db:
                    db.execute(f"PRAGMA encoding='{encoding}'")
                    db.execute("CREATE TABLE fixture_marker(value INTEGER)")
                invoke(reader, path, "repair-marks", provider, "seed")
                if mode == "abort":
                    with closing(sqlite3.connect(path)) as db, db:
                        db.execute("""CREATE TRIGGER stop_mark BEFORE INSERT ON repaired_events
                            WHEN NEW.id='é' BEGIN SELECT RAISE(ABORT,'fixture repair failed'); END""")
                previously = contents(path)
                result = invoke(binary, path, "repair-marks", provider, mode)
                state = contents(path)
                if mode == "abort":
                    assert result["SqliteErrorCode"] == 19 and state == previously
                    with closing(sqlite3.connect(path)) as db, db:
                        db.execute("DROP TRIGGER stop_mark")
                else:
                    assert result["partial"] == [True, True, True, True, True, False]
                    assert any(row[1] == "update" and row[2] == "repeat" for row in state["repair_audit"])
                    assert all(row[1] != "gone" for row in state["repaired_events"])
                resume = invoke(reader, path, "repair-marks", provider, "merge")
                assert resume["repairs"] >= 7
                sides.append((result, state, resume, contents(path)))
            assert sides[0] == sides[1] == sides[2], (provider, mode)
            cases[f"{encoding}/{mode}"] = hashlib.sha256(json.dumps(sides[0]).encode()).hexdigest()
        return cases

    cases = compare_encodings((("codex", "UTF-8"), ("claude", "UTF-16le"), ("codex", "UTF-16be")), compare)
    timings = {}
    for mode in ("ordinary", "damaged"):
        outputs = {}
        final = []
        for label, binary in bins.items():
            path = work / f"repair-cost-{mode}-{label}.db"
            values = invoke(binary, path, "repair-cost", "codex", mode, 1800)
            outputs[label] = {k: statistics.median(val[k] for val in values) for k in ("elapsedUs", "bytes")}
            final.append(contents(path))
        assert final[0] == final[1] == final[2]
        timings[mode] = outputs
    return {"cases": cases, "medianPer1800EventMerge": timings, "samplesPerBuild": 4}

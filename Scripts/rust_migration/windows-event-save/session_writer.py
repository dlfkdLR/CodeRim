"""Exercise the session writer through public repository operations and its shipped SQLite provider."""
from concurrent.futures import ThreadPoolExecutor
from contextlib import closing
import hashlib
import json
import os
import sqlite3
import statistics
import subprocess


def invoke(binary, *args):
    return json.loads(subprocess.check_output(["dotnet", binary, *map(str, args)],
                      env={**os.environ, "DOTNET_TieredCompilation": "0"}, timeout=90))


def seed(path, encoding, binary, provider):
    with closing(sqlite3.connect(path)) as db, db:
        db.execute(f"PRAGMA encoding='{encoding}'")
        db.execute("CREATE TABLE audit(sequence INTEGER PRIMARY KEY, name TEXT, id TEXT)")
    invoke(binary, path, "read", provider, 0, 0)
    with closing(sqlite3.connect(path)) as db, db:
        for table in ("events", "session_links", "session_metadata", "attachments"):
            for operation in ("insert", "update", "delete"):
                ref = "OLD" if operation == "delete" else "NEW"
                db.execute(f"""CREATE TRIGGER audit_{table}_{operation} AFTER {operation} ON {table}
                    BEGIN INSERT INTO audit(name,id) VALUES('{table}/{operation}',{ref}.id); END""")
        db.execute("INSERT INTO exclusions VALUES (?, ?)", (provider, "é"))
        db.execute("INSERT INTO cutoffs VALUES (?, -3)", (provider,))


def compare_encodings(cases, compare):
    # Each lane owns its files. Preserve input order and join all workers before
    # any timed writes, even if a comparison or a child process fails.
    results = {}
    with ThreadPoolExecutor(max_workers=3) as pool:
        pending = [pool.submit(compare, provider, encoding) for provider, encoding in cases]
        for future in pending:
            batch = future.result()
            if results.keys() & batch.keys():
                raise ValueError("Duplicate history comparison")
            results.update(batch)
    return results


def compare_session_writes(work, bins, library, contents):
    identity = invoke(bins["rust"], library, "session-writer-identity")
    assert identity["verified"] and identity["mismatchesRejected"] == 3

    def compare(provider, encoding):
        receipts = {}
        for mode in ("merge", "rebuild", "enumerator", "null-image", "link", "metadata", "attachment"):
            values = []
            for label, binary in bins.items():
                reader = bins["rust" if label == "release" else "release"]
                path = work / f"writer-{encoding}-{mode}-{label}.db"
                seed(path, encoding, reader, provider)
                seed_result = invoke(reader, path, "session-case", provider, "merge")
                assert seed_result["visited"][-1] == "disposed"
                table = {"link": "session_links", "metadata": "session_metadata", "attachment": "attachments"}.get(mode)
                if table:
                    with closing(sqlite3.connect(path)) as db, db:
                        db.execute(f"""CREATE TRIGGER stop_write BEFORE INSERT ON {table} WHEN NEW.id='한글'
                            BEGIN SELECT RAISE(ABORT,'injected write error'); END""")
                before = contents(path)
                result = invoke(binary, path, "session-case", provider, mode)
                after = contents(path)
                if mode in ("merge", "rebuild"):
                    assert result["events"] == 1 and result["visited"][-1] == "disposed"
                    assert after["audit"] != before["audit"]
                else:
                    expected = "SqliteException" if table else ("FormatException" if mode == "enumerator" else "InvalidOperationException")
                    assert result["error"] == expected and after == before, (provider, mode, result)
                    if table:
                        assert result["code"] == 19
                        with closing(sqlite3.connect(path)) as db, db:
                            db.execute("DROP TRIGGER stop_write")
                resumed = invoke(reader, path, "session-case", provider, "merge")
                assert resumed["events"] == 1
                values.append((result, after, resumed, contents(path)))
            assert values[0] == values[1] == values[2], (provider, mode)
            receipts[f"{provider}/{mode}"] = hashlib.sha256(json.dumps(values[0]).encode()).hexdigest()
        return receipts

    receipts = compare_encodings((("codex", "UTF-8"), ("claude", "UTF-16le"), ("Codex", "UTF-16be")), compare)
    timings = {}
    for provider in ("codex", "claude"):
        for links, images in ((1, 0), (300, 6), (1500, 1)):
            states, by_build = [], {}
            for label, binary in bins.items():
                path = work / f"session-cost-{provider}-{links}-{label}.db"
                samples = invoke(binary, path, "session-cost", provider, links, images)
                state = contents(path)
                assert len(state["session_links"]) == links and len(state["attachments"]) == links * images
                states.append(state)
                by_build[label] = {k: statistics.median(row[k] for row in samples) for k in ("elapsedUs", "bytes")}
            assert states[0] == states[1] == states[2]
            timings[f"{provider}/{links}x{images}"] = by_build
    return {"activeProviderIdentity": identity, "durableCases": receipts,
            "medianPerWarmMerge": timings, "warmSamplesPerBuild": 5}

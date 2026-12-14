"""Exercise event RETURNING, side effects and recovery through UsageRepository."""
from contextlib import closing
import hashlib
import json
import shutil
import sqlite3
from session_writer import compare_encodings, invoke


def compare_upserts(work, bins, contents):
    def compare(provider, encoding):
        receipts = {}
        seed = work / f"upsert-{provider}-seed.db"
        with closing(sqlite3.connect(seed)) as db, db:
            db.execute(f"PRAGMA encoding='{encoding}'")
            db.execute("CREATE TABLE audit(sequence INTEGER PRIMARY KEY, action TEXT, id TEXT)")
        invoke(bins["release"], seed, "event-upsert", provider, "plain", "array", "0")
        with closing(sqlite3.connect(seed)) as db, db:
            db.execute("INSERT INTO exclusions VALUES(?, 'blocked')", (provider,))
            for action in ("INSERT", "UPDATE"):
                db.execute(f"""CREATE TRIGGER audit_{action} AFTER {action} ON events
                    BEGIN INSERT INTO audit(action,id) VALUES('{action}',new.id); END""")
        scenarios = [("plain", "array", n) for n in (0, 1, 15, 16, 17, 96)]
        scenarios.extend((name, "list", 96) for name in (
            "rebuild", "ignore", "abort", "rollback", "null-input", "null-cached", "null-output",
            "odd-storage", "missing-id", "missing-model", "missing-project", "missing-projectId", "missing-session", "missing-row"))
        scenarios.extend([("throw", "stream", 96), ("plain", "stream", 96)])
        for mode, source, count in scenarios:
            records = []
            for side, binary in bins.items():
                path = work / f"upsert-{provider}-{side}-{mode}-{source}-{count}.db"
                shutil.copyfile(seed, path)
                with closing(sqlite3.connect(path)) as db, db:
                    if mode in ("ignore", "abort", "rollback"):
                        action = "RAISE(IGNORE)" if mode == "ignore" else f"RAISE({mode.upper()},'fixture event')"
                        db.execute(f"""CREATE TRIGGER interrupt BEFORE INSERT ON events WHEN new.id LIKE 'id-4-%'
                            BEGIN SELECT {action}; END""")
                    elif mode.startswith("null-") or mode == "odd-storage":
                        # A restored historical table may lack the modern NOT NULL columns.
                        db.execute("ALTER TABLE events RENAME TO original_events")
                        db.execute("""CREATE TABLE events(provider TEXT,id TEXT,time INTEGER,input INTEGER,cached INTEGER,
                            output INTEGER,written INTEGER,model TEXT,project TEXT,session TEXT,projectId TEXT,highContext INTEGER,
                            PRIMARY KEY(provider,id))""")
                        db.execute("INSERT INTO events VALUES(?,'restored',50,1,2,3,NULL,'m','p','s','p',1)", (provider,))
                        if mode.startswith("null-"):
                            db.execute(f"UPDATE events SET {mode[5:]}=NULL")
                        else:
                            db.execute("UPDATE events SET input=x'2D33',cached='-11tail',output=4.5,written=NULL")
                before = contents(path)
                result = invoke(binary, path, "event-upsert", provider, mode, source, str(count))
                after = contents(path)
                failed = mode in ("abort", "rollback", "throw") or mode.startswith(("missing-", "null-"))
                assert ("type" in result) == failed, (side, provider, mode, result)
                if failed:
                    assert after == before, (side, provider, mode)
                with closing(sqlite3.connect(path)) as db, db:
                    db.execute("DROP TRIGGER IF EXISTS interrupt")
                    if mode.startswith("null-"):
                        db.execute(f"UPDATE events SET {mode[5:]}=0")
                rollback_reader = bins["release" if side != "release" else "rust"]
                resumed = invoke(rollback_reader, path, "event-upsert", provider, "rebuild", "array", "20")
                assert "type" not in resumed
                records.append((result, after, resumed, contents(path)))
            assert all(r == records[0] for r in records), (provider, mode, source, count)
            text = json.dumps(records[0], sort_keys=True, default=lambda blob: {"blob": blob.hex()})
            receipts[f"{provider}/{mode}/{source}/{count}"] = hashlib.sha256(text.encode()).hexdigest()
        return receipts

    return compare_encodings((("codex", "UTF-8"), ("claude", "UTF-16be")), compare)

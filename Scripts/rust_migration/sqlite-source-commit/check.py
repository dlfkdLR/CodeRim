#!/usr/bin/env python3
"""Exercise actual SQLiteDatabase.commit, its write-error boundaries and simultaneous writers."""
import argparse
from contextlib import closing
import hashlib
import json
import os
from pathlib import Path
import runpy
import sqlite3
import statistics
import subprocess
import tempfile
import time

HERE = Path(__file__).resolve().parent
BUILD = runpy.run_path(str(HERE.parent/"analytics-db-contract/check.py"))["build"]
ENV = {**os.environ, "SWIFT_DETERMINISTIC_HASHING": "1"}


def invoke(exe, path, mode, steps=(), limit=2**63-1):
    value = subprocess.check_output([exe, path, mode, str(limit)], input=json.dumps(steps).encode(), env=ENV)
    return json.loads(value) if value else None


def snapshot(path):
    """All user-table values and storage types. Normalize the two runtime audit clocks only."""
    with closing(sqlite3.connect(path)) as db:
        assert db.execute("pragma integrity_check").fetchall() == [("ok",)]
        assert db.execute("pragma foreign_key_check").fetchall() == []
        tables = {"sqlite_master": db.execute("SELECT type,name,tbl_name,sql FROM sqlite_master ORDER BY type,name").fetchall()}
        for (name,) in db.execute("select name from sqlite_master where type='table' order by name"):
            names = [row[1] for row in db.execute(f'pragma table_info("{name}")')]
            cols = []
            for col in names:
                if col == "updated_at" and name in ("parsing_state", "session_metadata"):
                    for (stamp,) in db.execute(f'select updated_at from "{name}"'):
                        assert isinstance(stamp, float) and 0 < stamp <= time.time()+60
                    cols.append("typeof(updated_at)")
                else:
                    cols.extend((f'typeof("{col}")', f'hex("{col}")'))
            tables[name] = sorted(db.execute(f'select {",".join(cols)} from "{name}"').fetchall())
        return hashlib.sha256(json.dumps(tables, sort_keys=True).encode()).hexdigest()


def sql(path, statement):
    with closing(sqlite3.connect(path)) as db:
        db.executescript(statement)
        db.commit()


def step(number, count=1, mode="codex", expected=None, epoch=None):
    return dict(number=number, count=count, mode=mode, expected=expected, epoch=epoch)


def exercise(bins, directory):
    paths = {k:directory/(k+".sqlite") for k in bins}
    for k, path in paths.items():
        invoke(bins[k], path, "init")
    outcomes = []
    def edit(text):
        for path in paths.values(): sql(path, text)
    def compare(label, steps, *, mode="run", limit=2**63-1, failure=None):
        rows, images = {}, {}
        before = {k:snapshot(path) for k,path in paths.items()}
        for k, exe in bins.items():
            rows[k] = invoke(exe,paths[k],mode,steps,limit)["rows"]
            images[k] = snapshot(paths[k])
            if failure:
                if images[k]!=before[k] or rows[k][0][0]!="error" or failure not in rows[k][0][1]:
                    raise ValueError(f"{label}: {k} failed atomicity or error: {rows[k]}")
        if len({repr(v) for v in rows.values()})!=1 or len(set(images.values()))!=1:
            raise ValueError(f"{label}: results={rows}, tables={images}")
        outcomes.append([label,next(iter(rows.values())),next(iter(images.values()))])
        return outcomes[-1][1]
    for i, m in enumerate(["codex","claude","claude-exclude","evidence","anonymous","partial",
                           "no-counter","no-time","empty-id","pending"]):
        compare(m,[step(i+1,0 if m=="partial" else (i+1)*3,m)])
    compare("multi-batch and duplicate",[step(30,513),step(30,513),step(31,262,"claude")])
    compare("counter compare",[step(32,1,expected="saved")])
    compare("stale counter",[step(33,6,"bad-evidence",expected="empty")],failure="superseded")
    for raw, epoch in [("+42",42),("42x",0),("",0),("-9223372036854775808",-2**63),
                      ("9223372036854775808",0),("٤٢",0)]:
        for path in paths.values():
            with closing(sqlite3.connect(path)) as db:
                db.execute("insert or replace into app_metadata values('data_epoch',?)",(raw,)); db.commit()
        compare(f"epoch {raw!r}",[step(34,0,epoch=epoch)])
    compare("epoch wins before bad event",[step(35,2,"bad-event",epoch=-17)],failure="superseded")
    for m in ("bad-source","bad-checkpoint","bad-evidence","bad-event","bad-claude-key"):
        compare(m,[step(36,3,m)],failure="safe to store")
    compare("resource budget rolls back newly added evidence",[step(37,1,"evidence")],limit=1,failure="1 GB")
    compare("checkpoint only at capacity",[step(38,0)],limit=1)
    # Every failure occurs after real writes have started except the first evidence row.
    for i, (table, selector) in enumerate([
            ("partial_evidence","INSERT"),("usage_events","INSERT"),("session_counters","UPDATE"),
            ("parsing_state","UPDATE"),("session_metadata","UPDATE"),("analytics_backfill_sources","DELETE")]):
        edit("insert or ignore into analytics_backfill_sources(source_path) values('fixture');")
        edit(f"""create trigger rejected before {selector} on {table}
                  begin select raise(fail,'injected-{table}'); end""")
        compare(f"step failure {table}",[step(50+i,4,"evidence")],failure="injected-"+table)
        edit("drop trigger rejected")
        compare(f"retry {table}",[step(50+i,4,"evidence")])
    edit("""create table fixture_parent(id integer primary key);
            create table fixture_child(id integer references fixture_parent deferrable initially deferred);
            create trigger deferred_fault after update on parsing_state begin insert into fixture_child values(1); end;""")
    compare("deferred commit failure",[step(61,2,"evidence")],failure="FOREIGN KEY")
    edit("drop trigger deferred_fault")
    compare("commit retry",[step(61,2,"evidence")])
    # Keep a single writer live across schema invalidation, a wrong schema on an
    # empty event batch, an interrupted write, and recovery using the same cache.
    live=compare("reused connection after external schema and lock changes",[
        step(80,1), dict(step(81,1),setup="create trigger live_failure before update on session_metadata begin select raise(fail,'live fault'); end;"),
        dict(step(81,1),setup="drop trigger live_failure"),
        dict(step(82,0),setup="alter table usage_events rename to saved_events"), step(82,2),
        dict(step(82,0),setup="alter table saved_events rename to usage_events"),
        dict(step(83,1),setup="begin immediate"), dict(step(83,1),setup="rollback")])
    # SQLite can still prepare an unstepped event statement from its previous
    # schema on the first empty commit. The actual row write must fail.
    assert [r[0] for r in live[:3]]==["ok","error","ok"] and [r[0] for r in live[4:]]==["error","ok","error","ok"],live
    race=compare("two actor connections",[step(90,3,expected="saved")],mode="race")
    if sorted(v[0] for v in race)!=["error","ok"] or "superseded" not in race[0][1]:
        raise ValueError(f"Concurrent compare-and-swap result {race}")
    # Reopen last candidate state with every executable and append to each fresh backup.
    src=paths["candidate"]
    for k,dst in paths.items():
        backup=directory/(k+"-reopened.sqlite")
        with closing(sqlite3.connect(src)) as r,closing(sqlite3.connect(backup)) as w: r.backup(w)
        paths[k]=backup
    compare("bidirectional reopen",[step(91,4,expected="saved")])
    return {"scenarios":len(outcomes),"outcomeSha256":hashlib.sha256(json.dumps(outcomes).encode()).hexdigest(),
            "finalTablesSha256":outcomes[-1][-1],"observations":outcomes}


def bench(bins,directory):
    report={}
    for label,count,mode,repeats in [("checkpoint-only",0,"codex",140),("small-claude",8,"claude",80),
                                     ("full-codex",256,"codex",24),("partial",1,"evidence",65)]:
        samples={k:[] for k in bins}
        final=None
        for trial in range(7):
            for k in list(bins)[::1 if trial%2==0 else -1]:
                f=directory/(label+k+str(trial)+".sqlite")
                invoke(bins[k],f,"init")
                run=invoke(bins[k],f,"bench",[step(i+1,count,mode) for i in range(repeats)])
                sample=(run["last"],snapshot(f))
                if final is not None and sample!=final: raise ValueError(f"{label} warm commits changed persisted state")
                final=sample
                samples[k].append([run["wallNs"]/1e6,run["cpuNs"]/1e6])
        report[label]={"transactions":repeats,"eventsPerBatch":count,"samplesWallCpuMs":samples,
                       "medianWallCpuMs":{k:list(map(statistics.median,zip(*v))) for k,v in samples.items()}}
    return report


def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("--arch",choices=("arm64","x86_64"),required=True)
    p.add_argument("--archive",type=Path,required=True)
    p.add_argument("--previous-archive",type=Path,required=True)
    p.add_argument("--previous",required=True)
    p.add_argument("--output",type=Path,required=True)
    p.add_argument("--benchmark",action="store_true")
    a=p.parse_args()
    with tempfile.TemporaryDirectory(prefix="coderim-source-commit-") as name:
        root=Path(name)
        bins={k:BUILD(root/k,a.arch,archive,revision,HERE/"main.swift") for k,archive,revision in [
            ("published",None,None),("previous",a.previous_archive.resolve(),a.previous),("candidate",a.archive.resolve(),None)]}
        result=exercise(bins,root)
        if a.benchmark:result["benchmarks"]=bench(bins,root)
        a.output.write_text(json.dumps(result,indent=2)+"\n")
if __name__=="__main__":main()

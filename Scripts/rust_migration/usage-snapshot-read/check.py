#!/usr/bin/env python3
"""Read the public and candidate menu snapshots through their live SQLite actors."""
import argparse
from concurrent.futures import ThreadPoolExecutor
from contextlib import ExitStack
import hashlib
import importlib.util
import json
import math
from pathlib import Path
import platform
import random
import sqlite3
import statistics
import subprocess
import tempfile
import threading
import time

HERE = Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location("database_contract", HERE.parent / "analytics-db-contract/check.py")
contract = importlib.util.module_from_spec(spec)
spec.loader.exec_module(contract)
BASE = 1_710_048_600.0
EVENT = "INSERT INTO usage_events(event_key,occurred_at,input_tokens,cached_input_tokens,cache_write_input_tokens,output_tokens,source_generation,source_path,source_position) VALUES"


class Host:
    def __init__(self, executable, folder):
        folder.mkdir()
        self.path = folder / "profile.sqlite"
        self.proc = subprocess.Popen([executable, self.path], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)

    def call(self, **fields):
        self.proc.stdin.write(json.dumps({"utc": BASE, **fields}) + "\n")
        self.proc.stdin.flush()
        line = self.proc.stdout.readline()
        if not line:
            raise RuntimeError("The database actor terminated before returning its result")
        return json.loads(line)

    def close(self):
        self.proc.stdin.close()
        if self.proc.wait() != 0:
            raise RuntimeError("Database host failed")


def cases():
    rows = []
    def add(**values):
        rows.append(values)
    def event(name, utc, n, written="NULL"):
        return f"{EVENT}('{name}',{utc},{n},0,{written},1,0,'external',{len(rows)+100000})"
    add()
    add(sql=event("future", BASE + 2, 32))
    add(sql=event("later", BASE + 7, 19, 6))
    add(sql=event("older", BASE - 9000000, 41, 2))
    for when in [BASE, math.nextafter(BASE + 2, -math.inf), BASE + 2, BASE + 4, BASE + 7, BASE + 7, BASE - 10, BASE + 7]:
        add(utc=when)
    add(write=13)
    add(sql="BEGIN IMMEDIATE;" + event("rolled", BASE, 740))
    add(); add(sql="ROLLBACK")
    add(sql="BEGIN IMMEDIATE;" + event("committed", BASE, 508))
    add(sql="COMMIT")
    add(sql="INSERT INTO analytics_backfill_sources VALUES('history')")
    add(sql="INSERT INTO partial_evidence VALUES('past',1,20000.0)")
    add(sql=f"INSERT INTO partial_evidence VALUES('now',2,{BASE})")
    add(sql="DELETE FROM partial_evidence;DELETE FROM analytics_backfill_sources")
    add(utc=BASE+50,clear=True)
    add(utc=BASE+70,write=14)
    add(sql=event("before-rename", BASE+80, 3, 0))
    add(sql="ALTER TABLE usage_events RENAME TO snapshot_hold")
    add()
    add(sql="ALTER TABLE snapshot_hold RENAME TO usage_events")
    add(sql=event("overflow", BASE-1, 2**63-1, 0))
    add(utc=BASE+9000)
    add(sql="DELETE FROM usage_events WHERE event_key='overflow'",utc=BASE+9000)
    add(sql="PRAGMA ignore_check_constraints=ON;" + event("negative", BASE-1000, -5, -1))
    add(sql="DELETE FROM usage_events WHERE event_key='negative'")
    # Domestic and international DST transitions, the skipped Pacific/Apia date,
    # month changes and a fractional-hour offset all feed the real Foundation calendar.
    zones=["UTC","America/Los_Angeles","Europe/Berlin","Australia/Lord_Howe","Asia/Kathmandu","Pacific/Apia"]
    anchors=[BASE,1710064800,1711846800,1730613600,1325239200,1709251199]
    rng=random.Random(9417)
    for n in range(175):
        at=rng.choice(anchors)+rng.choice([-86400,-3601,-1,0,0.125,1,3599,86400])
        row={"utc":at, "zone":rng.choice(zones), "monday":bool(n%2)}
        if n%9==0:
            row["sql"]=event("seed"+str(n),at,17+n,"NULL" if n%2 else "3")
        add(**row)
        add(**{k:v for k,v in row.items() if k!="sql"})
    return rows


def compare(hosts):
    rows=[]
    for index, step in enumerate(cases()):
        values={side:h.call(**step)["snapshot"] for side,h in hosts.items()}
        expected=next(iter(values.values()))
        if any(result!=expected for result in values.values()):
            raise ValueError(f"{index}: {step} => {values}")
        rows.append(expected)
    assert rows[0][4]=="unavailable"
    assert rows[5][3]!=rows[6][3] and rows[6][3]==rows[7][3]
    assert rows[13]==rows[14]==rows[15] and rows[16]!=rows[17]
    assert sum(r[:1]==["error"] for r in rows)>=3
    return {"calls":len(rows),"sqlErrors":sum(r[:1]==["error"] for r in rows),
            "fullOutputSha256":hashlib.sha256(json.dumps(rows).encode()).hexdigest()}


def concurrent_wal(host):
    seed = """WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<3000)
    INSERT INTO usage_events(event_key,occurred_at,input_tokens,cached_input_tokens,output_tokens,source_generation,source_path,source_position)
    SELECT 'race'||i,1710048500.0,8,0,1,0,'race',i FROM n"""
    host.call(sql=seed+";"+EVENT+"('signal',1710048500.0,5,0,NULL,1,0,'signal',1)")
    stop = threading.Event()
    ready = threading.Event()
    commits = []
    errors = []

    def write():
        db = sqlite3.connect(host.path, isolation_level=None)
        try:
            assert db.execute("PRAGMA journal_mode").fetchone()[0]=="wal"
            while not stop.is_set():
                flag = len(commits)%2 == 0
                db.execute("BEGIN IMMEDIATE")
                db.execute("UPDATE usage_events SET input_tokens=? WHERE event_key='signal'", (23 if flag else 5,))
                if flag:
                    db.execute("INSERT OR REPLACE INTO app_metadata VALUES('partial_source_quality:race','1')")
                else:
                    db.execute("DELETE FROM app_metadata WHERE key='partial_source_quality:race'")
                db.execute("COMMIT")
                commits.append(flag)
                ready.set()
                time.sleep(.001)
        except Exception as err:
            errors.append(str(err))
            ready.set()
        finally:
            db.close()

    writer=threading.Thread(target=write)
    writer.start()
    observed=set()
    try:
        if not ready.wait(5):
            raise RuntimeError("Concurrent writer failed to open")
        for n in range(160):
            # Descending instants force reads while both sides of each update commit atomically.
            result=host.call(utc=BASE+20-n/128)["snapshot"]
            state=(int(result[3].split(",")[0]),result[4],result[5])
            assert state in {(24005,"exact","no"),(24023,"partial","yes")},state
            observed.add(state)
    finally:
        stop.set()
        writer.join()
    assert not errors and len(commits)>2 and len(observed)==2,(errors,commits,observed)
    return {"reads":160,"writerCommits":len(commits),"observed":sorted(observed)}


def bench(hosts):
    sql="""WITH RECURSIVE s(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM s WHERE n<18000)
    INSERT INTO usage_events(event_key, occurred_at,input_tokens,cached_input_tokens,cache_write_input_tokens,output_tokens,source_generation,source_path,source_position)
    SELECT 'b'||n,1700000000.0+n,100,1,CASE WHEN n%11=1 THEN NULL ELSE 2 END,7,0,'b',n FROM s"""
    for h in hosts.values():
        h.call(sql=sql)
    out={}
    for label,utc,step,count in [("cache hit",1700019000,0,2000),("advancing into events",1700000700,10,70),
                                 ("cold dormant history",1800000000,-86401,22),("active uncached",1700018400,-3,21)]:
        samples={s:{"wall":[],"cpu":[]} for s in hosts}
        for i in range(9):
            last=[]
            for side in (list(hosts) if i%2==0 else list(reversed(hosts))):
                h=hosts[side];h.call(utc=utc+10000000)
                r=h.call(utc=utc,stride=step,count=count);assert r["snapshot"][0]!="error"
                last.append(r["snapshot"])
                for field,unit in [("wall","ns"),("cpu","cpu")]:samples[side][field].append(r[unit]/count)
            assert all(v==last[0] for v in last)
        out[label]={"callsPerRound":count,"rounds":9,"unit":"ns/call","samples":samples,
            "medians":{s:{k:statistics.median(z) for k,z in data.items()} for s,data in samples.items()}}
    return out


if __name__=="__main__":
    p=argparse.ArgumentParser();p.add_argument("--arch",default=platform.machine());p.add_argument("--archive",required=True,type=Path)
    p.add_argument("--benchmark",action="store_true");args=p.parse_args()
    with tempfile.TemporaryDirectory() as name, ExitStack() as stack:
        work=Path(name)
        # Only the builds overlap. Both must finish before opening the SQLite
        # actors, running the WAL writer or starting the timed comparisons.
        with ThreadPoolExecutor(max_workers=2) as pool:
            builds = {side: pool.submit(contract.build, work / (side + "-build"), args.arch,
                                        archive=lib, driver=HERE / "main.swift")
                      for side, lib in [("public", None), ("candidate", args.archive)]}
            paths = {side: job.result() for side, job in builds.items()}
        def hosts(prefix):
            result={}
            for k,path in paths.items():
                host=Host(path,work/(prefix+k));stack.callback(host.close);result[k]=host
            return result
        print(json.dumps(compare(hosts("test"))))
        print(json.dumps({s: concurrent_wal(h) for s,h in hosts("wal").items()}))
        if args.benchmark:print(json.dumps(bench(hosts("bench"))))

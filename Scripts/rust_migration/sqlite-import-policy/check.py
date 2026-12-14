#!/usr/bin/env python3
"""Compare real collector import policies in isolated, concurrently updated SQLite databases."""
import argparse
from concurrent.futures import ThreadPoolExecutor
from contextlib import ExitStack
import hashlib
import importlib.util
import itertools
import json
from pathlib import Path
import platform
import sqlite3
import statistics
import subprocess
import tempfile
import threading

HERE = Path(__file__).resolve().parent
CUTOFFS = [None, "0", "-0.0", 1, 1710048600.125, "5e-324", "1e309", "-inf", "+infinity",
           "nan", "nan(0x140)", "0x1.123p25", "1_000", " 1", "1\0junk", "", b"7.25", b"2\xff"]
EPOCHS = [None, 0, -84, "00031", "+123", "-0", "+0009000", "1.0", "1e2", "-9223372036854775808",
          "9223372036854775807", "9223372036854775808", " 1", "42\0", b"13", b"2\xff"]
SCHEMA_CHANGES = [
    "ALTER TABLE app_metadata RENAME TO metadata_backup",
    "CREATE TABLE app_metadata(key TEXT, wrong TEXT)",
    "DROP TABLE app_metadata",
    "CREATE VIEW app_metadata AS SELECT key,abs(-9223372036854775808) AS value FROM metadata_backup",
    "DROP VIEW app_metadata",
    "ALTER TABLE metadata_backup RENAME TO app_metadata",
]


class Host:
    def __init__(self, executable, path):
        self.path = path
        self.process = subprocess.Popen([executable, path], stdin=subprocess.PIPE,
                                        stdout=subprocess.PIPE, text=True)
        if self.process.stdout.readline().strip() != "ready":
            self.process.wait(timeout=5)
            raise RuntimeError("SQLiteDatabase did not initialize")
        self.sql = sqlite3.connect(path, isolation_level=None)

    def read(self, count=1):
        self.process.stdin.write(str(count) + "\n")
        self.process.stdin.flush()
        return json.loads(self.process.stdout.readline())

    def close(self):
        self.sql.close()
        self.process.stdin.close()
        if self.process.wait(timeout=10):
            raise RuntimeError("SQLiteDatabase host failed during shutdown")


def assign(sql, cutoff, epoch):
    sql.execute("BEGIN IMMEDIATE")
    try:
        for key, value in [("import_cutoff", cutoff), ("data_epoch", epoch)]:
            sql.execute("DELETE FROM app_metadata WHERE key=?", (key,))
            if value is not None:
                sql.execute("INSERT INTO app_metadata(key, value) VALUES(?, ?)", (key, value))
        sql.execute("COMMIT")
    except sqlite3.Error:
        sql.rollback()
        raise


def compare(hosts, digest):
    rows = [host.read()["result"] for host in hosts]
    assert all(row == rows[0] for row in rows), rows
    digest.update(json.dumps(rows[0], ensure_ascii=True).encode())
    return rows[0]


def read_during_resets(host, expected):
    running = threading.Event()
    stop = threading.Event()
    commits = 0
    errors = []

    def write():
        nonlocal commits
        sql = sqlite3.connect(host.path, isolation_level=None)
        try:
            while not stop.is_set():
                assign(sql, *[(1000, 11), (2000, 22)][commits % 2])
                commits += 1
                if commits >= 2:
                    running.set()
        except sqlite3.Error as error:
            errors.append(str(error))
        finally:
            sql.close()
            running.set()

    writer = threading.Thread(target=write)
    writer.start()
    try:
        assert running.wait(10), "writer failed to start"
        seen = host.read(4000)["seen"]
    finally:
        stop.set()
        writer.join(10)
    assert not writer.is_alive() and not errors, errors
    assert commits >= 2 and sorted(seen) == sorted(expected), (seen, expected, commits)
    return {"consistentReads": 4000, "concurrentCommits": commits, "observed": seen}


def timings(hosts):
    results = {}
    for name, values in [("empty", (None, None)), ("populated", ("1710048600.125", "30012"))]:
        for host in hosts:
            assign(host.sql, *values)
            host.read(100)
        costs = [[] for _ in hosts]
        for pair in range(9):
            order = range(len(hosts))
            for i in (reversed(order) if pair % 2 else order):
                costs[i].append(hosts[i].read(3000)["cpuNs"] / 3000)
        results[name] = {"cpuNsPerRead": costs, "medians": [statistics.median(x) for x in costs]}
    return results


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--archive", required=True, type=Path)
    parser.add_argument("--arch", default=platform.machine())
    parser.add_argument("--benchmark", action="store_true")
    args = parser.parse_args()
    spec = importlib.util.spec_from_file_location("database_contract", HERE.parent / "analytics-db-contract/check.py")
    contract = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(contract)
    digest = hashlib.sha256()
    errors = []
    comparisons = 0
    with tempfile.TemporaryDirectory() as name, ExitStack() as stack:
        root = Path(name)
        with ThreadPoolExecutor(max_workers=2) as pool:
            jobs = {label: pool.submit(contract.build, root / label, args.arch, archive=archive, driver=HERE / "main.swift")
                    for label, archive in (("public", None), ("rust", args.archive))}
            binaries = {label: job.result() for label, job in jobs.items()}
        hosts = []
        for label, binary in binaries.items():
            host = Host(binary, root / (label + ".sqlite"))
            stack.callback(host.close)
            hosts.append(host)
        for values in itertools.product(CUTOFFS, EPOCHS):
            for host in hosts:
                assign(host.sql, *values)
            compare(hosts, digest)
            comparisons += 1
        for sql in SCHEMA_CHANGES:
            for host in hosts:
                host.sql.execute(sql)
            row = compare(hosts, digest)
            if row[0] in ("statement", "step"):
                errors.append(row)
            comparisons += 1
        assert {row[0] for row in errors} == {"statement", "step"}, errors
        expected = []
        for values in [(1000, 11), (2000, 22)]:
            for host in hosts:
                assign(host.sql, *values)
            expected.append(compare(hosts, digest))
            comparisons += 1
        report = {"comparisons": comparisons, "digest": digest.hexdigest(), "errors": errors,
                  "concurrentReset": [read_during_resets(host, expected) for host in hosts]}
        if args.benchmark:
            report["benchmark"] = timings(hosts)
        print(json.dumps(report))


if __name__ == "__main__":
    main()

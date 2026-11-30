#!/usr/bin/env python3
"""Compare displayed root totals using the real session reader and a private WAL database."""
import argparse
import hashlib
import json
import os
import platform
import sqlite3
import subprocess
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
RELEASE = "14c332b30fd35cd266b40a4f9384b4b065b63707"

def build(directory, arch, archive, revision=None, driver=None, native=True):
    directory.mkdir(parents=True, exist_ok=True)
    def source(name):
        path = "Sources/CodeRim/" + name + ".swift"
        if revision:
            return subprocess.check_output(["git", "show", revision + ":" + path], cwd=ROOT, text=True)
        return (ROOT / path).read_text()

    def declaration(text, start):
        first = text.index(start)
        return text[first:text.index("\n}", first) + 2]

    pieces = [source(name) for name in (
        "Notch/AgentSession", "Notch/ActivitySummary", "Notch/SessionTokenReader",
        "Notch/NotchSQLiteStore", "Domain/UsageProvider", "Utilities/TokenFormatter")]
    if revision != RELEASE:
        pieces.append(source("Sources/UsageStorageIdentity"))
    palette = source("Notch/NotchDesign")
    pieces.extend([declaration(source("Notch/ClaudeSessionMonitor"), "enum ClaudeSubagentRows {"),
                   declaration(palette, "enum NotchPalette {"), declaration(palette, "extension Color {"),
                   "enum AppPaths { static var databaseURL: URL { fatalError() }; "
                   "static var applicationSupportDirectory: URL { fatalError() } }"])
    product = directory / "Product.swift"
    product.write_text("\n".join(pieces))
    flags = ["-D", "CODERIM_RUST_ACCOUNTING", "-I", ROOT / "Rust/bridge/include", archive] if native else []
    binary = directory / "reader"
    subprocess.run(["swiftc", "-target", arch+"-apple-macos14.0", "-swift-version", "6",
                    "-O", "-whole-module-optimization", "-warnings-as-errors",
                    "-I", ROOT / "Sources/CSQLite", product, driver or HERE/"main.swift",
                    *flags, "-lsqlite3", "-o", binary], check=True)
    return binary

def identity(provider, raw):
    return hashlib.sha256((("claude-session|" if provider == "claude" else "")+raw).encode()).hexdigest()

def suite(directory, binaries):
    path = directory / "합성 ?#% accounting.sqlite"
    writer = sqlite3.connect(path)
    writer.executescript("""
        PRAGMA journal_mode=WAL;
        CREATE TABLE session_metadata(session_id TEXT, parent_session_id TEXT);
        CREATE INDEX parent ON session_metadata(parent_session_id);
        CREATE TABLE usage_events(session_id TEXT, input_tokens, output_tokens);
        CREATE INDEX events ON usage_events(session_id);
    """)
    readers = [subprocess.Popen([binary, path], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                text=True) for binary in binaries]
    observations = []
    def check(provider, roots, expected=None):
        request = json.dumps({"provider":provider, "roots":roots}, ensure_ascii=True)
        outputs = []
        for reader in readers:
            reader.stdin.write(request+"\n")
            reader.stdin.flush()
            outputs.append(json.loads(reader.stdout.readline()))
        assert all(x == outputs[0] for x in outputs), (provider, len(roots), outputs)
        if expected is not None:
            assert outputs[0] == expected, (expected, outputs[0])
        observations.append(outputs[0])
        return outputs[0]

    try:
        for provider in ("codex","claude"):
            raws = ["root-"+str(i) for i in range(260)] + ["Å", "A\u030a", "👾"*64, "x\0y"]
            roots = [{"row":"row-"+str(i),"raw":raw} for i,raw in enumerate(raws)]
            ids = [identity(provider, raw) for raw in raws]
            for i, key in enumerate(ids):
                child, grandchild = key+"a", key+"b"
                writer.executemany("INSERT INTO session_metadata VALUES (?,?)", [
                    (key,None), (child,key), (grandchild,child)])
                writer.executemany("INSERT INTO usage_events VALUES (?,?,?)", [
                    (key,i,0), (child,2,3), (grandchild,4,5)])
            writer.commit()
            for n in (0,1,8,63,127,128,129,255,256,257,len(roots)):
                check(provider, roots[:n], {"row-"+str(i):i+14 for i in range(n)})
            check(provider, [roots[0],{"row":"alias","raw":raws[0]},
                             {**roots[1],"remote":"fixture-host"}, {"row":"nil","raw":None},
                             {"row":"over","raw":"👾"*64+"x"}], {"row-0":14,"alias":14})
            check(provider, [{"row":"Å","raw":raws[2],"remote":"r"},
                             {"row":"A\u030a","raw":raws[1]}], {})
            check(provider, [roots[1],{**roots[2],"parent":raws[1]}])
            writer.execute("INSERT INTO usage_events VALUES (?,7,9)",(ids[0],))
            check(provider, roots[:1], {"row-0":14})
            writer.commit()
            check(provider, roots[:1], {"row-0":30})
            writer.execute("UPDATE session_metadata SET parent_session_id=? WHERE session_id=?",
                           (ids[2],ids[0]))
            writer.commit()
            check(provider, roots[:1], {})
            # One poisoned group must retain exactly the public prefix of that
            # batch, and later batches must still contribute their own results.
            ordered = sorted(ids)
            for index in (0,126,127,128,255):
                bad = ordered[index]
                writer.execute("SAVEPOINT initial_values")
                writer.execute("INSERT INTO usage_events VALUES (?,?,0)", (bad,2**63-1))
                writer.execute("RELEASE initial_values")
                values = check(provider, roots)
                assert 0 < len(values) < len(roots)
                writer.execute("DELETE FROM usage_events WHERE rowid=last_insert_rowid()")
                writer.commit()
            for value in (None,-91,1.125,"restored"):
                writer.execute("UPDATE usage_events SET input_tokens=? WHERE session_id=?",(value,ids[3]))
                writer.commit()
                check(provider,roots[3:4])
        writer.execute("ALTER TABLE usage_events RENAME TO archived_fixture")
        writer.commit()
        check("codex", [{"row":"active","raw":"root-1"}], {})
        writer.execute("ALTER TABLE archived_fixture RENAME TO usage_events")
        writer.commit()
        check("codex", [{"row":"active","raw":"root-1"}], {"active":15})
    finally:
        for reader in readers:
            reader.stdin.close()
            reader.wait()
        writer.close()
    assert all(p.returncode==0 for p in readers)
    return observations

def check_batch_snapshots(directory, arch, binaries):
    library = directory / 'batch_writer.dylib'
    subprocess.run(['clang', '-arch', arch, '-O2', '-dynamiclib', HERE/'batch_writer.c',
                    '-lsqlite3', '-o', library], check=True)
    roots = [{"row":str(i), "raw":"root-"+str(i % 257)} for i in range(270)]
    order = sorted((identity("codex", raw), raw) for raw in {root["raw"] for root in roots})
    ranks = {raw:i for i, (_,raw) in enumerate(order)}
    expected = {root["row"]:10 if ranks[root["raw"]] < 128 else 85 for root in roots}
    for index, binary in enumerate(binaries):
        path = directory / f"update-{index}.sqlite"
        with sqlite3.connect(path) as writer:
            writer.executescript("""
                PRAGMA journal_mode=WAL;
                CREATE TABLE session_metadata(session_id TEXT PRIMARY KEY, parent_session_id TEXT);
                CREATE TABLE usage_events(session_id TEXT, input_tokens INTEGER, output_tokens INTEGER);
            """)
            writer.executemany("INSERT INTO usage_events VALUES (?,9,1)", ((key,) for key,_ in order))
            writer.commit()
            env = {**os.environ, "DYLD_INSERT_LIBRARIES":str(library), "CODERIM_FAMILY_FIXTURE":str(path)}
            results = subprocess.check_output([binary, path], env=env, text=True,
                input=json.dumps({"provider":"codex","roots":roots})+"\n")
            assert json.loads(results) == expected
        writer.close()

if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--archive", type=Path, required=True)
    parser.add_argument("--arch", default=platform.machine(), choices=["arm64","x86_64"])
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as temp:
        directory = Path(temp).resolve()
        binaries = [build(directory/"public", args.arch, None, RELEASE, native=False),
                    build(directory/"candidate", args.arch, args.archive.resolve(strict=True))]
        states = suite(directory, binaries)
        check_batch_snapshots(directory, args.arch, binaries)
        trace = json.dumps(states,sort_keys=True).encode()
        print(f"{len(states)} family queries, {sum(map(len, states))} rows on {args.arch}: "
              f"{hashlib.sha256(trace).hexdigest()}")

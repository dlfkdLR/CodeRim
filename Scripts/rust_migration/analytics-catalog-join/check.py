#!/usr/bin/env python3
"""Compare the released and Rust analytics collector against one synthetic pair of retained databases."""
import argparse
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import platform
import sqlite3
import subprocess
import tempfile

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
spec = importlib.util.spec_from_file_location("analytics_db_contract", HERE.parent / "analytics-db-contract/check.py")
database = importlib.util.module_from_spec(spec)
spec.loader.exec_module(database)
SOURCES = ["Notch/AgentSession", "Notch/NotchSQLiteStore", "Notch/CodexStore", "Notch/CodexChatTitle",
           "Utilities/TranscriptLines", "App/AppPaths", "Domain/UsageProvider", "Sources/CodexAnalyticsNames"]
END = 1_793_530_800


def build(work, arch, archive):
    collector = "Sources/CodeRim/Sources/CodexUsageCollector.swift"
    source = ((ROOT / collector).read_text() if archive else subprocess.check_output(
        ["git", "show", f"{database.RELEASE}:{collector}"], cwd=ROOT, text=True))
    start = source.index("    func analyticsSnapshot(")
    method = source[start:source.index("\n    }", start) + 6]
    work.mkdir()
    driver = work / "main.swift"
    driver.write_text((HERE / "main.swift").read_text().replace("    // PRODUCT_ANALYTICS_METHOD", method))
    sources = ["Sources/CodeRim/" + name + ".swift" for name in SOURCES]
    if not archive:
        sources.append("Sources/CodeRim/Sources/UsageStorageIdentity.swift")
    return database.build(work / "build", arch, archive, driver=driver, additional_sources=sources)


def populate(root):
    labels = ["é", "e\u0301", "k", "하나", "프로젝트", "Codex"]
    with sqlite3.connect(root / "state_5.sqlite") as catalog, sqlite3.connect(root / "usage.sqlite") as db:
        catalog.execute("CREATE TABLE threads(id,rollout_path,cwd,name,title,project_id,archived,tokens_used,created_at_ms,updated_at_ms)")
        catalog.execute("CREATE TABLE projects(id,name)")
        catalog.executemany("INSERT INTO projects VALUES(?,?)", list(enumerate(labels)))
        for i in range(32):
            thread = "thread-" + str(i % 29)
            rollout = str(root / ("exists" if i % 5 == 0 else "missing"))
            catalog.execute("INSERT INTO threads VALUES(?,?,?,?,?,?,?,?,?,?)",
                            (thread, rollout, "/synthetic/Codex", f"title {i}", "", i % 6, i % 2,
                             100 + i, None if i % 8 == 0 else 1000 * (END - i),
                             None if i % 7 == 0 else 1000 * (END - (i % 5) + 1)))
            if i % 4:
                sid = hashlib.sha256(thread.encode()).hexdigest()
                db.execute("""INSERT INTO usage_events(event_key,occurred_at,model,input_tokens,cached_input_tokens,
                              output_tokens,cache_write_input_tokens,session_id,project_path,source_path,
                              source_generation,source_position) VALUES(?,?,?,?,?,?,?,?,?,?,?,?)""",
                           (str(i), END - i, "fixture", i + 1, 0, 1, 0, sid, "p" + str(i % 2), "fixture", 0, i))
        (root / "exists").write_text("synthetic")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--archive", type=Path, required=True)
    parser.add_argument("--arch", choices=["arm64", "x86_64"], default=platform.machine())
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="coderim-analytics-catalog-") as tmp:
        root = Path(tmp)
        environment = {**os.environ, "SWIFT_DETERMINISTIC_HASHING": "1"}
        candidates = [build(root / "public", args.arch, None), build(root / "rust", args.arch, args.archive.resolve(strict=True))]
        subprocess.run([candidates[0], root], check=True, env=environment)
        populate(root)
        count = 0
        for cutoff in [None, str(END - 12), str(END), "invalid"]:
            if cutoff is not None:
                with sqlite3.connect(root / "usage.sqlite") as db:
                    db.execute("INSERT OR REPLACE INTO app_metadata(key,value) VALUES('import_cutoff',?)", (cutoff,))
            output = [subprocess.check_output([exe, root, "read"], env=environment) for exe in candidates]
            if output[0] != output[1]:
                raise RuntimeError(f"Collector output differed for cutoff {cutoff!r}")
            frames = [json.loads(line) for line in output[0].splitlines()]
            if cutoff is None and not (frames[0]["indexed"] and frames[0]["projects"] and frames[0]["sessions"]):
                raise RuntimeError("Populated collector paths were not exercised")
            if cutoff is None:
                for exe in candidates:
                    parallel = subprocess.check_output([exe, root, "parallel"], env=environment)
                    if parallel != output[0] * 6:
                        raise RuntimeError("Concurrent catalog requests changed retained results")
                count += len(frames) * 6
            count += len(frames)
        # Current databases use keyed project digests. A project with an official saved
        # name must keep it even if its chat catalog advertises another name.
        project_id = hashlib.sha256(b"named project").hexdigest()
        generic_id = hashlib.sha256(b"unresolved project").hexdigest()
        with sqlite3.connect(root / "usage.sqlite") as db:
            db.execute("""UPDATE usage_events SET project_path=CASE WHEN substr(session_id,1,1)<'8'
                          THEN ? ELSE ? END""", (project_id, generic_id))
            db.execute("""INSERT INTO session_metadata(session_id,project_id,project_name,updated_at)
                          SELECT DISTINCT session_id,project_path,'Saved project',? FROM usage_events
                          WHERE project_path=?""", (END, project_id))
        for generic_name in [True, False]:
            if not generic_name:
                with sqlite3.connect(root / "usage.sqlite") as db:
                    db.execute("""INSERT OR REPLACE INTO session_metadata(session_id,project_id,project_name,updated_at)
                                  SELECT DISTINCT session_id,project_path,'Second saved project',? FROM usage_events
                                  WHERE project_path=?""", (END, generic_id))
            results = [subprocess.check_output([exe, root, "read"], env=environment) for exe in candidates]
            if results[0] != results[1]:
                raise RuntimeError("Collector changed a stored project title or its session memberships")
            frames = [json.loads(line) for line in results[0].splitlines()]
            names = dict(frames[0]["projects"])
            if names[project_id] != "Saved project" or names[generic_id] in ("", "Unknown Project"):
                raise RuntimeError("The named and catalog-enriched projects were not exercised")
            if generic_name and names[generic_id] == "Saved project":
                raise RuntimeError("The fixture must keep metadata for the two groups independent")
            if not generic_name and names[generic_id] != "Second saved project":
                raise RuntimeError("The second saved name was replaced")
            count += len(frames)
        print(f"{args.arch}: {count} released and candidate collector outputs matched")


if __name__ == "__main__":
    main()


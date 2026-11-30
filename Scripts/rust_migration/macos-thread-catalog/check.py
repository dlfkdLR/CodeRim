#!/usr/bin/env python3
"""Compare complete CodexStore.threads results on read-only synthetic SQLite catalogs."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import random
import sqlite3
from statistics import median
import subprocess
import tempfile

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
PUBLIC = "14c332b30fd35cd266b40a4f9384b4b065b63707"


def identifier(i):
    return f"a0000000-9999-4abc-9001-{i:012x}"


def fixture(directory, name, parents, archive, *, legacy=False, nocase=False):
    path = directory / (name + ".db")
    db = sqlite3.connect(path)
    try:
        collation = " COLLATE NOCASE" if nocase else ""
        db.execute(
            "CREATE TABLE threads(id TEXT"
            + collation
            + ", rollout_path, cwd, title, archived, updated_at)"
        )
        if not legacy:
            for column in (
                "name",
                "source",
                "agent_nickname",
                "project_id",
                "model",
                "reasoning_effort",
                "daybreak_enabled",
                "tokens_used",
                "updated_at_ms",
                "created_at",
                "created_at_ms",
            ):
                db.execute("ALTER TABLE threads ADD COLUMN " + column)
            db.execute("CREATE TABLE projects(id, name)")
            db.executemany(
                "INSERT INTO projects VALUES(?,?)",
                [("p0", "자료"), ("p2", "e\u0301"), ("p1", "unknown project")],
            )
        for i, parent in enumerate(parents):
            key = identifier(i)
            title = "# Files mentioned by the user:" if i % 23 == 0 else f"Thread {i}"
            archived = int(archive(i))
            rollout = str(directory / "synthetic.jsonl")
            row = [key, rollout, "/synthetic/자료", title, archived, 1620000000 + i]
            if not legacy:
                parent_id = (
                    parent
                    if isinstance(parent, str)
                    else identifier(parent)
                    if parent is not None
                    else None
                )
                spawn = {
                    "subagent": {
                        "thread_spawn": {
                            "parent_thread_id": parent_id,
                            "agent_nickname": f"子 {i}",
                        }
                    }
                }
                source = "" if parent is None else json.dumps(spawn, ensure_ascii=False)
                row += [
                    f"N {i}" if i % 11 == 2 else "",
                    source,
                    "child" if i % 5 == 1 else "",
                    f"p{i % 3}",
                    "m" if i % 2 == 0 else None,
                    "high",
                    i % 2,
                    i if i % 7 else -1,
                    1720000000000 + i if i % 4 else None,
                    1620000000,
                    None,
                ]
            db.execute(
                "INSERT INTO threads VALUES(" + ",".join("?" for _ in row) + ")", row
            )
        db.commit()
        assert db.execute("PRAGMA integrity_check").fetchone() == ("ok",)
    finally:
        db.close()


def fixtures(directory):
    directory.joinpath("synthetic.jsonl").write_text(
        json.dumps(
            {
                "type": "event_msg",
                "payload": {"type": "user_message", "message": "읽기 전용 카탈로그"},
            }
        )
        + "\n"
    )
    with sqlite3.connect(directory / "desktop.db") as db:
        db.execute(
            "CREATE TABLE local_thread_catalog(thread_id,display_title,source_updated_at)"
        )
        db.executemany(
            "INSERT INTO local_thread_catalog VALUES(?,?,?)",
            [(identifier(i), "화면 " + str(i), i + 100) for i in range(0, 800, 6)],
        )
    rng = random.Random(37293)
    cases = []

    def add(name, edges, archived=lambda i: False, **options):
        fixture(directory, name, edges, archived, **options)
        cases.append(name)

    add("empty", [])
    add("legacy", [None] * 20, lambda i: i % 3 == 0, legacy=True)
    add("cycle", [1, 2, 0, 1, 4, 6, 700, 6, "not-a-uuid", identifier(0).upper()])
    add(
        "nocase",
        [identifier(1).upper(), 2, 3, None, 1, 2, None],
        lambda i: i in (1, 2),
        nocase=True,
    )
    add("limit64", list(range(1, 91)) + [None], lambda i: i not in (0, 2, 4, 6))
    add(
        "batch128",
        [i + 155 if i < 155 else None for i in range(310)],
        lambda i: i >= 155,
    )
    for n in range(16):
        add(
            "random-" + str(n),
            [rng.choice([None, -1, *range(100)]) if i % 4 else None for i in range(90)],
            lambda i: (i + n) % 3 == 0,
        )
    # Both optional catalogs keep the first valid spelling of a Swift-equivalent ID.
    labels = ["	codex", "한", "한", "團體" * 80, "團體" * 81, "가" * 160,
              "가" * 161, "e\u0301" * 160, "e\u0301" * 161, "A\r\nB", "A\nB",
              "   제어\u00a0", "A\x00tail", b"A\xfeB", None, 78, " 👩‍💻 "]
    add("catalog-labels", [None] * len(labels))
    with sqlite3.connect(directory / "catalog-labels.db") as projects, sqlite3.connect(
        directory / "desktop.db"
    ) as desktop:
        for i, value in enumerate(labels):
            thread = "label-" + str(i)
            project = "é" + str(i)
            projects.execute("UPDATE threads SET id=?,project_id=?,name='',title='' WHERE id=?",
                             (thread, project, identifier(i)))
            projects.executemany("INSERT INTO projects VALUES(?,?)",
                                 [("e\u0301" + str(i), value), (project, "fallback")])
            desktop.executemany("INSERT INTO local_thread_catalog VALUES(?,?,?)",
                                [(thread, "fallback", -3), (thread, value, 2)])
    add("cost-flat", [None] * 600)
    add("cost-star", [None] + [0] * 599)
    add("cost-chain", [None] + list(range(599)))
    add("cost-cycle", list(range(1, 600)) + [0])
    cases.append("missing")
    directory.joinpath("cases.json").write_text(json.dumps(cases))
    return cases


def build(binary, ref, arch, archive):
    binary.parent.mkdir()
    sources = []
    for name in [
        "Notch/CodexStore",
        "Notch/NotchSQLiteStore",
        "Notch/CodexChatTitle",
        "Notch/CodexProfile",
        "Notch/AgentSession",
        "Utilities/TranscriptLines",
    ]:
        relative = "Sources/CodeRim/" + name + ".swift"
        output = binary.parent / Path(relative).name
        output.write_bytes(
            subprocess.check_output(["git", "show", ref + ":" + relative], cwd=ROOT)
            if ref
            else (ROOT / relative).read_bytes()
        )
        sources.append(output)
    flags = (
        []
        if ref
        else [
            "-D",
            "CODERIM_RUST_ACCOUNTING",
            "-I",
            ROOT / "Rust/bridge/include",
            archive,
        ]
    )
    subprocess.run(
        [
            "swiftc",
            "-target",
            arch + "-apple-macos14.0",
            "-swift-version",
            "6",
            "-O",
            "-whole-module-optimization",
            "-warnings-as-errors",
            "-Xlinker",
            "-fatal_warnings",
            "-I",
            ROOT / "Sources/CSQLite",
            *sources,
            HERE / "main.swift",
            *flags,
            "-lsqlite3",
            "-o",
            binary,
        ],
        check=True,
    )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--archive", type=Path, required=True)
    parser.add_argument("--arch", default=platform.machine())
    parser.add_argument("--benchmark", type=Path)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="coderim-catalog-") as tmp:
        root = Path(tmp)
        directory = root / "synthetic"
        directory.mkdir()
        cases = fixtures(directory)
        executables = {
            name: root / name / "catalog" for name in ("public", "candidate")
        }
        for mode, binary in executables.items():
            build(
                binary,
                PUBLIC if mode == "public" else None,
                args.arch,
                args.archive.resolve(strict=True),
            )
        env = {**os.environ, "SWIFT_DETERMINISTIC_HASHING": "1", "TZ": "UTC"}
        original = None
        databases = {p: p.read_bytes() for p in directory.glob("*.db")}
        for binary in executables.values():
            output = subprocess.check_output([binary, directory], env=env)
            if original is None:
                original = output
            elif output != original:
                raise ValueError("CodexStore returned different catalog rows")
        states = [json.loads(line) for line in original.splitlines()]
        assert len(states) == len(cases) * 10 and any(
            len(rows) == 600 for rows in states
        )
        assert any(row[6] for rows in states for row in rows)
        assert all(p.read_bytes() == values for p, values in databases.items())
        # Scratch rollout URLs are unique per run; exclude only that prefix in the cross-arch checksum.
        canonical = original.replace(
            str(directory).replace("/", r"\/").encode(), b"<fixture>"
        ).replace(str(directory).encode(), b"<fixture>")
        print(
            args.arch,
            len(states),
            sum(map(len, states)),
            hashlib.sha256(canonical).hexdigest(),
            flush=True,
        )
        if args.benchmark:
            results = {}
            checks = {}
            for repeat in range(7):
                for mode in list(executables)[:: 1 if repeat % 2 == 0 else -1]:
                    for line in subprocess.check_output(
                        [executables[mode], directory, "bench"], text=True, env=env
                    ).splitlines():
                        name, check, ns = line.split()
                        if checks.setdefault(name, check) != check:
                            raise ValueError(name)
                        results.setdefault(name, {}).setdefault(mode, []).append(
                            float(ns)
                        )
            args.benchmark.write_text(
                json.dumps(
                    {
                        key: {
                            "samplesNs": values,
                            "medianNs": {k: median(v) for k, v in values.items()},
                        }
                        for key, values in results.items()
                    },
                    indent=2,
                )
                + "\n"
            )


if __name__ == "__main__":
    main()

"""Exercise both shipped usage search views in a network-isolated disposable profile."""

import argparse
from datetime import datetime, timedelta, timezone
import json
from pathlib import Path
import sqlite3
import subprocess
import sys
import tempfile
import time
import unicodedata

HERE = Path(__file__).resolve().parent
SUITE = HERE.parent
sys.path.insert(0, str(SUITE))
from benchmark_gui_idle import isolated_process
from check_macos_data_rollback import PROFILE


def seed(home):
    root = home / ".codex"
    dates = datetime.now(timezone.utc).replace(
        hour=11, minute=0, second=0, microsecond=0
    ) - timedelta(days=1)
    folder = root / "sessions"
    folder.mkdir(parents=True)
    for i in range(1, 115):
        key = f"a700{i:04x}-1234-4aaa-8777-999999999999"
        title = f"Study Café {i:03}"
        meta = dict(
            type="session_meta",
            timestamp=dates.isoformat(),
            payload=dict(
                id=key,
                cwd="/workspace/" + title,
                timestamp=dates.isoformat(),
                model="gpt-5.4",
            ),
        )
        counts = dict(input_tokens=i * 50, output_tokens=i, cached_input_tokens=0)
        event = dict(
            type="event_msg",
            timestamp=dates.isoformat(),
            payload=dict(
                type="token_count",
                info=dict(last_token_usage=counts, total_token_usage=counts),
            ),
        )
        (folder / (key + ".jsonl")).write_text(
            json.dumps(meta) + "\n" + json.dumps(event) + "\n"
        )
    with sqlite3.connect(root / "state_5.sqlite") as db:
        db.execute(
            "CREATE TABLE threads(id TEXT, rollout_path TEXT, cwd TEXT, name TEXT, title TEXT, archived INTEGER, updated_at INTEGER, tokens_used INTEGER)"
        )
        for i in range(1, 22):
            key = f"a710{i:04x}-1234-4aaa-8777-999999999999"
            title = f"Indexed Résumé {i:03}"
            db.execute(
                "INSERT INTO threads VALUES(?,?,?,?,?,?,?,?)",
                (
                    key,
                    str(folder / (key + ".jsonl")),
                    "/workspace/index",
                    title,
                    title,
                    0,
                    int(dates.timestamp()) + i,
                    i * 43,
                ),
            )


def exercise(bundle, output):
    output.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(
        dir="/private/tmp", prefix="coderim-settings-window-search-"
    ) as name:
        tmp = Path(name)
        source = (SUITE / "settings-window/main.swift").read_text()
        marker = 'if command == "tree"'
        script = tmp / "main.swift"
        script.write_text(
            source.replace(
                marker, (HERE / "actions.swift.inc").read_text() + "\n" + marker, 1
            )
        )
        observer = tmp / "search-observer"
        subprocess.run(["swiftc", "-O", script, "-o", observer], check=True)
        cpu = tmp / "process-usage"
        subprocess.run(
            [
                "xcrun",
                "clang",
                "-O2",
                SUITE / "mac_process_usage.c",
                "-framework",
                "CoreGraphics",
                "-framework",
                "CoreFoundation",
                "-o",
                cpu,
            ],
            check=True,
        )
        app = tmp / "CodeRim.app"
        subprocess.run(["ditto", bundle, app], check=True)
        subprocess.run(["codesign", "--verify", "--deep", "--strict", app], check=True)
        profile = tmp / "profile"
        profile.mkdir()
        seed(profile / "home")
        policy = profile / "fixture.sb"
        policy.write_text(PROFILE)
        states = []
        with isolated_process(
            app / "Contents/MacOS/CodeRim",
            profile,
            policy,
            [
                "-AppleInterfaceStyle",
                "Dark",
                "-AppleLanguages",
                "(en)",
                "-sessionsEnabled",
                "YES",
            ],
        ) as (proc, home, _):

            def act(*args):
                return subprocess.check_output(
                    [observer, str(proc.pid), app, *args], text=True, timeout=30
                ).strip()

            def counters():
                return json.loads(subprocess.check_output([cpu, str(proc.pid)]))

            def tree(label, expected):
                for _ in range(48):
                    result = act("tree")
                    if expected(unicodedata.normalize("NFC", result)):
                        break
                    time.sleep(0.15)
                path = output / (label + ".txt")
                path.write_text(result.replace(str(home), "<fixture home>") + "\n")
                if not expected(unicodedata.normalize("NFC", result)):
                    raise AssertionError(f"Unexpected {label}: see {path}")
                return unicodedata.normalize("NFC", result)

            dbpath = home / "Library/Application Support/CodexMeter/CodexMeter.sqlite"
            for _ in range(300):
                if dbpath.exists():
                    with sqlite3.connect(dbpath.as_uri() + "?mode=ro", uri=True) as db:
                        try:
                            if (
                                db.execute(
                                    "SELECT count(DISTINCT session_id) FROM usage_events"
                                ).fetchone()[0]
                                == 114
                            ):
                                break
                        except sqlite3.OperationalError:
                            pass
                time.sleep(0.2)
            else:
                raise RuntimeError("114 imports did not finish")
            act("open")
            act("resize", "960", "672")
            win = act("select", "Usage")

            def capture(name, expected):
                t = tree(name, expected)
                rows = [
                    line.split("|")[3:]
                    for line in t.splitlines()
                    if ("Study Café" in line or "Indexed Résumé" in line)
                    and "|AXTextField|" not in line
                ]
                footer = [
                    line.split("|")[-1]
                    for line in t.splitlines()
                    if "Showing " in line or "No matching chats" in line
                ]
                states.append(dict(name=name, rows=rows, footer=footer))
                subprocess.run(
                    [
                        "/usr/sbin/screencapture",
                        "-x",
                        "-o",
                        "-l",
                        win,
                        output / (name + ".png"),
                    ],
                    check=True,
                )

            act("press", "All time")
            capture("ranked", lambda t: "Study Café 114" in t)
            captures = [
                ("ranked-name", "cafe 11", "Study Café 114"),
                ("ranked-missing", "AX No Match", "No matching chats"),
                ("ranked-index", "resume 020", "Indexed Résumé 020"),
            ]
            for label, query, result in captures:
                act("set-search", query)
                capture(label, lambda t: result in t)
            act("press", "Overview")
            tree("overview", lambda t: "Open Sessions" in t)
            act("press", "Open Sessions")
            capture("sessions", lambda t: "Study Café" in t and "Indexed Résumé" in t)
            for label, query, result in [
                ("session-name", "cafe 01", "Study Café 010"),
                ("session-index", "resume 020", "Indexed Résumé 020"),
                ("session-missing", "AX No Match", "No matching chats."),
                ("session-cleared", "", "Showing up to 100"),
            ]:
                act("set-search", query)
                capture(label, lambda t: result in t)
            act("set-search", "resume 020")
            tree("before-select", lambda t: "Indexed Résumé 020" in t)
            act("press", "Indexed Résumé 020")
            capture(
                "selected",
                lambda t: (
                    "|AXButton||Back|" in t
                    and "usage.sessions.search" not in t
                    and "AXTextField" not in t
                ),
            )
            act("press", "Back")
            capture("returned", lambda t: "AXTextField" in t and "Study Café" in t)
            timings = []
            for i in range(6):
                before = counters()
                for j, q in enumerate(
                    ["absent search", "cafe 09", "resume 01", "absent again"]
                ):
                    act("set-search", q)
                    expected = [
                        "No matching chats",
                        "Study Café 090",
                        "Indexed Résumé 010",
                        "No matching chats",
                    ][j]
                    tree("cost-last", lambda t: expected in t)
                after = counters()
                timings.append(
                    {
                        k: after[k] - before[k]
                        for k in ["cpu_ms", "energy_nj", "interrupt_wakeups"]
                    }
                )
            (output / "journey.json").write_text(
                json.dumps(
                    dict(states=states, perFourQueries=timings),
                    indent=2,
                    ensure_ascii=False,
                )
                + "\n"
            )


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("bundle", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    exercise(args.bundle, args.output)

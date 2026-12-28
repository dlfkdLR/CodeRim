#!/usr/bin/env python3
"""Run the macOS collector, activity and v1 comparisons in private scratch directories."""
import argparse
from datetime import datetime, timedelta, timezone
from hashlib import sha256
from itertools import permutations
import json
from math import ceil
import os
from pathlib import Path
import platform
import shlex
import shutil
import sqlite3
import stat
from statistics import median
import subprocess
import sys
import tempfile

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[3]
COMPAT = ROOT / "rust/compat"
sys.path.insert(0, str(COMPAT / "baseline/macos"))
from benchmark import prepare


def digest(path):
    return sha256(path.read_bytes()).hexdigest()


def now():
    return datetime.now(timezone.utc).isoformat(timespec="seconds")


def summary(values):
    values = sorted(values)
    return dict(median=median(values), p95=values[ceil(len(values) * .95) - 1],
                low=values[0], high=values[-1])


def build_swift(scratch, dest):
    """Link just the app modules, with the same import paths as the local test build."""
    arch = platform.machine()
    objects = scratch / "out/Intermediates.noindex"
    products = scratch / "out/Products/Debug"
    links = objects / f"CodeRim.build/Debug/CodeRimTests-p.build/Objects-normal/{arch}/CodeRimTests.LinkFileList"
    inputs = [p for p in shlex.split(links.read_text()) if Path(p).parent != links.parent]
    sdk = subprocess.check_output(["xcrun", "--sdk", "macosx", "--show-sdk-path"], text=True).strip()
    subprocess.run([
        "xcrun", "swiftc", "-parse-as-library", "-package-name", "coderim", "-swift-version", "6",
        "-target", arch + "-apple-macosx14.0", "-sdk", sdk, "-I", products, "-F", products,
        "-I", ROOT / "Sources/CSQLite", "-I", scratch / "checkouts/CodexBar/Sources/CSQLite3",
        "-Xcc", "-fmodule-map-file=" + str(objects / "GeneratedModuleMaps/CQuickJS.modulemap"),
        HERE / "Probe.swift", *inputs, "-Xlinker", "-dead_strip", "-Xlinker", "-rpath",
        "-Xlinker", products, "-framework", "Sparkle", "-lsqlite3", "-o", dest / "Probe",
    ], check=True)


def build_rust(source, side, dest):
    """Never inject the probe into a developer's checkout. Keep the two targets separate."""
    with tempfile.TemporaryDirectory(prefix="coderim-data-build-") as work:
        tree = Path(work) / "rust"
        tree.mkdir()
        for name in ("Cargo.toml", "Cargo.lock", "rust-toolchain.toml"):
            shutil.copyfile(source / name, tree / name)
        for name in ("apps", "crates", "platform", "compat", "xtask"):
            shutil.copytree(source / name, tree / name, ignore=shutil.ignore_patterns("target"))
        examples = tree / "crates/runtime/examples"
        examples.mkdir(exist_ok=True)
        shutil.copyfile(HERE / "turn.rs", examples / "turn.rs")
        target = tree / "target"
        release = target / "release"

        def cargo(cmd, package, *args):
            subprocess.run(["cargo", cmd, "--release", "--frozen", "-j", "2", "--target-dir",
                            target, "-p", package, *args], cwd=tree, check=True)

        cargo("build", "coderim-storage", "--example", "collect")
        shutil.copy(release / "examples/collect", dest / side)
        if side == "old":
            cargo("rustc", "coderim-storage", "--example", "collect", "--",
                  "-C", "link-arg=-framework", "-C", "link-arg=Foundation")
            shutil.copy(release / "examples/collect", dest / "linked")
        cargo("build", "coderim-runtime", "--example", "turn")
        shutil.copy(release / "examples/turn", dest / f"turn-{side}")
        cargo("build", "coderim-desktop", "-p", "coderim-cli")
        shutil.copy(release / "coderim-desktop", dest / f"{side}-desktop")
        if side == "new":
            shutil.copy(release / "coderim-preview", dest / "coderim-preview")


def isolated(home):
    return dict(PATH="/usr/bin:/bin", HOME=str(home), CFFIXED_USER_HOME=str(home),
                CODEX_HOME=str(home / ".codex"), CODERIM_DATA_DIR=str(home / "swift"),
                CODERIM_PREVIEW_DATA_DIR=str(home / "preview"))


def collect(binaries, cycles):
    # The child in compat/measure.py owns a single collector process for each peak RSS reading.
    orders = list(permutations(binaries))
    result = dict(start=now(), binaries={k: digest(v) for k, v in binaries.items()},
                  order=[" ".join(o) for o in orders], cycles=cycles, batches=[])
    for n in (10_000, 100_000):
        with tempfile.TemporaryDirectory(prefix="coderim-collect-") as tmp:
            stage = Path(tmp).resolve()
            source = prepare(stage, n)
            group = dict(events=n, bytes=source.stat().st_size, sha256=digest(source),
                         append_bytes=(stage / "append").stat().st_size, data={})
            for i, order in enumerate(orders * cycles):
                for name in order:
                    target = stage / "sample"
                    cmd = [sys.executable, "-B", COMPAT / "measure.py", binaries[name],
                           "--sample", target, str(n)]
                    env = dict(os.environ, HOME=str(stage), CFFIXED_USER_HOME=str(stage),
                               CODEX_HOME=str(stage / "codex"))
                    row = json.loads(subprocess.check_output(cmd, env=env, timeout=300))
                    assert row["replay_processed_bytes"] == row["replay_fingerprint_bytes"] == 0
                    assert row["append_processed_bytes"] == group["append_bytes"]
                    assert digest(source) == group["sha256"]
                    stages = ("initial", "replay", "append")
                    metrics = [round(row[s + "_seconds"] * 1000, 6) for s in stages]
                    metrics.append(int(row["peak_rss_bytes"]))
                    verified = row["append_fingerprint_bytes"]
                    data = group["data"].setdefault(name, dict(rows=[], verified=verified))
                    assert verified == data["verified"]
                    data["rows"].append(metrics)
                    print(n, i + 1, name, *metrics, flush=True)
                    shutil.rmtree(target)
            for data in group["data"].values():
                data["stats"] = dict(zip(("initial_ms", "replay_ms", "append_ms", "rss_bytes"),
                                         map(summary, zip(*data["rows"]))))
            result["batches"].append(group)
    result["end"] = now()
    return result


def run(home, *args, status=0):
    out = subprocess.run(args, env=isolated(home), timeout=60, capture_output=True, text=True)
    if out.returncode != status:
        raise RuntimeError((args[0], out.returncode, out.stdout[-200:], out.stderr[-700:]))
    return out.stdout


def snapshots(binaries):
    with tempfile.TemporaryDirectory(prefix="coderim-v1-") as tmp:
        base = Path(tmp).resolve()
        states = []
        readers = [binaries / "swift-cli", binaries / "coderim-preview"]
        for age in (3, 270, 330, 600):
            home = base / str(age)
            src = home / "input/codex/sessions"
            src.mkdir(parents=True)
            event = datetime.now(timezone.utc) - timedelta(seconds=age)
            ts = event.isoformat(timespec="milliseconds").replace("+00:00", "Z")
            units = dict(input_tokens=1000, cached_input_tokens=400, output_tokens=200)
            events = [
                ("session_meta", dict(id="11111111-1122-1111-2200-000000000001",
                                      model="gpt-5.5", cwd="/synthetic/Orion")),
                ("event_msg", dict(type="task_started")),
                ("event_msg", dict(type="token_count",
                                   info=dict(last_token_usage=units, total_token_usage=units))),
            ]
            path = src / "log.jsonl"
            path.write_text("".join(json.dumps(dict(timestamp=ts, type=t, payload=p),
                                               separators=(",", ":")) + "\n" for t, p in events))
            initial = digest(path)
            run(home, binaries / "Probe", "usage", home)
            for side in ("old", "new"):
                stage = home / side
                stage.mkdir()
                for index in (1, 2):
                    scan = json.loads(run(stage, binaries / (side + "-desktop"), "--scan", home / "input"))
                    assert scan[0]["events"] == 1
                    assert (scan[0]["parsedBytes"] == 0) == (index == 2)
                    shutil.copyfile(stage / "preview/snapshot.json", home / f"{side}-{index}.json")
                assert digest(path) == initial
            for side in ("swift", "old", "new"):
                for index in (1, 2):
                    snap = home / f"{side}-{index}.json"
                    rows = json.loads(snap.read_text())["providers"]
                    local = next(p for p in rows if p["id"] == "codex")["localUsage"]
                    row = [age, side, index, local["updatedAt"], local["periodsAsOf"], local["state"]]
                    assert local["state"] == "ready" and local["totals"]["today"]["totalTokens"] == 1200
                    for binary in readers:
                        text = run(home, binary, "usage", "--json", "--provider", "codex", "--snapshot", snap)
                        line, = json.loads(text)["providers"]
                        usage = line["localUsage"]
                        assert usage["totals"]["today"]["totalTokens"] == 1200
                        row.append(usage["state"])
                    expected = "stale" if side == "old" and age > 300 else "ready"
                    assert row[-2:] == [expected, expected], row
                    states.append(row)

        # Use the very same published timestamp for the inclusive/exclusive boundary.
        clock = {}
        for key, cmd in [("swift", [binaries / "Probe", "clock", home]),
                         ("rust", [binaries / "turn-new", home, "0"])]:
            rows = [line.lower().split() for line in run(home, *cmd).splitlines()]
            assert rows == [["299", "ready"], ["300", "ready"], ["301", "stale"]], rows
            clock[key] = rows
        return dict(usage=states, clock=clock, rows=selections(base / "all", binaries, readers))


def selections(stage, binaries, readers):
    stage.mkdir()
    run(stage, binaries / "new-desktop", "--scan", COMPAT / "baseline/macos/inputs")
    full = stage / "preview/snapshot.json"
    data = json.loads(full.read_text())
    data["providers"] = [p for p in data["providers"] if p["enabled"]]
    old = stage / "legacy.json"
    old.write_text(json.dumps(data))
    run(stage, binaries / "Probe", "rows", stage)
    cases = []
    for doc in (full, stage / "swift-v1.json", old):
        for binary in readers:
            for target in (None, "both", "all", "copilot"):
                extra = [] if target is None else ["--provider", target]
                status = 69 if doc == old and target == "copilot" else 0
                text = run(stage, binary, "usage", "--json", "--snapshot", doc, *extra, status=status)
                rows = [] if status else json.loads(text)["providers"]
                inactive = sum(r["limits"]["state"] == "disabled" for r in rows)
                expected = (2, 0)
                if target == "copilot":
                    expected = (0, 0) if status else (1, 1)
                if target == "all" and doc != old:
                    expected = (70, 68)
                assert (len(rows), inactive) == expected, (doc.name, binary.name, target)
                cases.append([doc.name, binary.name, target or "default", status, len(rows), inactive])
    return cases


def visibility(binaries):
    """Use real Darwin hidden flags, including one on the selected root itself."""
    with tempfile.TemporaryDirectory(prefix="coderim-visibility-") as tmp:
        home = Path(tmp).resolve()
        root = home / ".chosen/codex"
        files = ("active/one.jsonl", ".backup/two.jsonl", "Archive.app/Contents/log.jsonl",
                 "Document.rtfd/log.jsonl", "active/.dot.jsonl", "flagged/copy.jsonl",
                 "listed/hidden.jsonl")
        for i, name in enumerate(files):
            path = root / name
            path.parent.mkdir(exist_ok=True, parents=True)
            units = dict(input_tokens=1000 + i, cached_input_tokens=400, output_tokens=200)
            info = dict(last_token_usage=units, total_token_usage=units)
            rows = [
                dict(type="session_meta", payload=dict(id=f"session-{i}", model="gpt-5.5")),
                dict(type="event_msg", timestamp="2026-01-15T10:05:00Z",
                     payload=dict(type="token_count", info=info)),
            ]
            path.write_text("".join(json.dumps(row) + "\n" for row in rows))
        (root / "alias").symlink_to(root)
        for item in (root, root / "flagged", root / "listed/hidden.jsonl"):
            os.chflags(item, stat.UF_HIDDEN)
            assert item.stat().st_flags & stat.UF_HIDDEN
        result = []
        for side, count, total in [("old", 7, 8421), ("new", 1, 1200)]:
            stage = home / side
            stage.mkdir()
            for step in (1, 2):
                output = run(stage, binaries / f"{side}-desktop", "--scan", home / ".chosen",
                             "--as-of", "2026-01-15T12:00:00Z", "--zone", "UTC")
                scan, = json.loads(output)
                data = json.loads((stage / "preview/snapshot.json").read_text())
                row = next(p for p in data["providers"] if p["id"] == "codex")
                tokens = row["localUsage"]["totals"]["today"]["totalTokens"]
                assert (scan["files"], scan["events"], scan["unavailable"], tokens) == (count, count, 0, total)
                assert (scan["parsedBytes"] == 0) == (step == 2)
                result.append(dict(side=side, step=step, tokens=tokens, scan=scan))
        return result


def exchange(binaries):
    """Reopen each side in a separate desktop process, including the new event on B."""
    with tempfile.TemporaryDirectory(prefix="coderim-switch-") as tmp:
        home = Path(tmp).resolve()
        source = COMPAT / "baseline/macos"
        raw = home / "legacy"
        raw.mkdir()
        for name, provider in [("CodexMeter", "codex"), ("Claude", "claude")]:
            db = sqlite3.connect(raw / f"{name}.sqlite")
            db.executescript((source / "schema.sql").read_text())
            db.executescript((source / f"{provider}.sql").read_text())
            db.close()

        def originals():
            return {file.name: digest(file) for file in sorted(raw.glob("*.sqlite"))}

        def app(*args, status=0):
            return run(home, binaries / "new-desktop", *args, "--as-of", "2026-01-15T12:00:00Z",
                       "--zone", "UTC", status=status)

        def scan(name, tokens):
            folder = home / name / "codex"
            folder.mkdir(parents=True)
            units = dict(input_tokens=tokens, cached_input_tokens=0, output_tokens=0)
            info = dict(last_token_usage=units, total_token_usage=units)
            rows = [
                dict(type="session_meta", payload=dict(id=name, model="gpt-5.5")),
                dict(type="event_msg", timestamp="2026-01-15T11:40:00Z",
                     payload=dict(type="token_count", info=info)),
            ]
            (folder / "test.jsonl").write_text("".join(json.dumps(row) + "\n" for row in rows))
            app("--scan", folder.parent)

        def totals():
            data = json.loads(app("--recover"))
            return {row["id"]: {key: value["totalTokens"] for key, value in row["localUsage"]["totals"].items()}
                    for row in data["providers"] if row.get("localUsage")}

        original = originals()
        scan("trial", 432)
        stages = [totals()]
        review = json.loads(app("--preview-migration", raw))
        app("--migrate", raw, "--confirm", review["confirmation"])
        stages.append(totals())
        app("--rollback", status=1)
        kept, = json.loads(app("--kept-histories"))
        stale = json.loads(app("--preview-restore", kept["id"]))
        scan("novel", 100)
        app("--restore", kept["id"], "--confirm", stale["confirmation"], status=1)
        stages.append(totals())
        for imported in (False, True):
            kept, = json.loads(app("--kept-histories"))
            assert kept["imported"] == imported and kept["expiresAt"] is None
            review = json.loads(app("--preview-restore", kept["id"]))
            app("--restore", kept["id"], "--confirm", review["confirmation"])
            stages.append(totals())
        assert original == originals()
        assert [t["codex"]["all-time"] for t in stages] == [432, 1577, 1677, 432, 1677]
        assert stages[1]["codex"] == {"today": 1200, "week": 1255, "month": 1365, "all-time": 1577}
        assert stages[1]["claude"] == {"today": 189, "week": 324, "month": 324, "all-time": 324}
        assert stages[2] == stages[4]
        return dict(originals=original, stages=stages, rollback_exit=1, stale_confirmation_exit=1)


def turn_inputs(base, epoch):
    def line(kind, payload, offset):
        ts = datetime.fromtimestamp(epoch + offset, timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
        return (json.dumps(dict(type=kind, timestamp=ts, payload=payload), separators=(",", ":")) + "\n").encode()

    key = "11111111-1122-1111-2200-000000000001"
    start = line("session_meta", dict(id=key, cwd="/tmp/Orion", source="desktop"), -12)
    start += line("event_msg", dict(type="task_started"), -6)
    cases = [(16, 1, "ref"), (500, 1, "ref"), (512, 1, "large"), (640, 1, "large"),
             (8, 80, "many"), (8, 80, "skip"), (16, 1, "stop"), (16, 1, "wait")]
    detail = {}
    for i, (size, count, kind) in enumerate(cases):
        name = f"p-{i}-{kind}"
        folder = base / name
        (folder / "sessions").mkdir(parents=True)
        db = sqlite3.connect(folder / "state_5.sqlite")
        db.execute("CREATE TABLE threads (id TEXT, rollout_path TEXT, cwd TEXT, name TEXT, title TEXT, "
                   "archived INTEGER, updated_at INTEGER)")
        db.execute("INSERT INTO threads VALUES (?,?,?,?,?,?,?)",
                   (key, str(folder / "sessions/log.jsonl"), "/tmp/Orion", "Orion", "", 0, epoch))
        db.commit()
        db.close()
        end = {"wait": "request_user_input", "stop": "turn_aborted"}.get(kind, "task_complete")
        output = dict(type="function_call_output", output="x" * (size * 1024))
        pieces = [start, line("response_item", output, 2) * count, line("event_msg", dict(type=end), 7)]
        for k, part in enumerate(pieces):
            (folder / f"{k}.part").write_bytes(part)
        detail[name] = dict(kib=size, times=count, terminal=end, append=len(pieces[1]),
                            sha256=sha256(b"".join(pieces)).hexdigest(), readers={})
    return detail


def turns(binaries, cycles):
    # Fixed clock and bytes from the earlier paired activity comparison.
    epoch = 1798475404
    with tempfile.TemporaryDirectory(prefix="coderim-turn-") as tmp:
        base = Path(tmp).resolve()
        detail = turn_inputs(base, epoch)
        commands = {"swift": [binaries / "Probe", "activity"], "before": [binaries / "turn-old"],
                    "after": [binaries / "turn-new"]}
        for order in list(permutations(commands)) * cycles:
            for side in order:
                output = run(base, *commands[side], base, str(epoch))
                for name, data in detail.items():
                    assert digest(base / name / "sessions/log.jsonl") == data["sha256"]
                    rows = [line.split() for line in output.splitlines() if line.split()[0] == name]
                    assert len(rows) == (3 if name.endswith("-skip") else 4)
                    values = [[int(k), state, int(events)] for _, k, state, events, _ in rows]
                    item = data["readers"].setdefault(side, dict(values=values, ns=[]))
                    assert item["values"] == values and values[-1][-1] == 0
                    if side == "after":
                        assert all(r[1] == "Running" for r in values[:-2])
                        assert values[-2][-1] == int(data["terminal"] != "turn_aborted")
                    item["ns"].append([int(row[4]) for row in rows])
        for data in detail.values():
            for item in data["readers"].values():
                rows = item.pop("ns")
                item["median_ns"] = [median(r) for r in zip(*rows)]
                item["p95_ns"] = [sorted(r)[ceil(len(rows) * .95) - 1] for r in zip(*rows)]
    return dict(epoch=epoch, n=6 * cycles, cases=detail)


def metadata(bins, old, new):
    def read(*cmd):
        return subprocess.check_output(cmd, text=True, cwd=new).strip().splitlines()[0]

    return dict(
        machine=dict(os=read("sw_vers", "-productVersion"), build=read("sw_vers", "-buildVersion"),
                     chip=read("sysctl", "-n", "machdep.cpu.brand_string"), arch=platform.machine(),
                     rustc=read("rustc", "-V"), swift=read("xcrun", "swiftc", "-version")),
        inputs={label: {path: digest(tree / path) for path in (
            "Cargo.lock", "crates/storage/examples/collect.rs", "crates/storage/src/collect.rs",
            "crates/runtime/src/activity.rs", "crates/runtime/src/history.rs", "apps/desktop/src/offline.rs"
        )} for label, tree in [("before", old), ("after", new)]},
        binaries={name: digest(bins / name) for name in (
            "old-desktop", "new-desktop", "coderim-preview", "swift-cli", "Probe", "turn-old", "turn-new"
        )},
    )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("before", type=Path, help="path to the pre-change rust directory")
    parser.add_argument("out", type=Path, help="new JSON output path")
    parser.add_argument("--swift-cli", type=Path, required=True)
    parser.add_argument("--swift-build", type=Path, default=ROOT / ".build/coderim-build")
    parser.add_argument("--swift-collector", type=Path,
                        default=ROOT / ".build/rust-rewrite/mac-baseline/mac-baseline")
    parser.add_argument("--cycles", type=int, default=4, choices=range(1, 11), help="6 runs per cycle")
    args = parser.parse_args()
    if not __debug__ or sys.platform != "darwin":
        parser.error("use a macOS Python interpreter with assertions enabled")
    if args.out.exists() or args.out.is_symlink():
        parser.error("use a new output path")
    old = args.before.resolve()
    new = ROOT / "rust"
    if old == new:
        parser.error("the unchanged baseline must be a separate tree")
    with tempfile.TemporaryDirectory(prefix="coderim-bins-") as tmp:
        bins = Path(tmp).resolve()
        shutil.copy(args.swift_cli, bins / "swift-cli")
        shutil.copy(args.swift_collector, bins / "swift")
        build_swift(args.swift_build.resolve(), bins)
        build_rust(old, "old", bins)
        build_rust(new, "new", bins)
        result = metadata(bins, old, new)
        result["collector"] = collect(dict(swift=bins / "swift", before=bins / "old",
                                           after=bins / "new"), args.cycles)
        result["cli"] = snapshots(bins)
        result["visibility"] = visibility(bins)
        result["exchange"] = exchange(bins)
        result["turn"] = turns(bins, args.cycles)
        result["control"] = collect({k: bins / k for k in ("old", "linked", "new")}, 2)
        with args.out.open("x") as file:
            json.dump(result, file, separators=(",", ":"))
            file.write("\n")


if __name__ == "__main__":
    main()

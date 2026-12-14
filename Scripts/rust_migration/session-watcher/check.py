#!/usr/bin/env python3
"""Compare the session watcher's path filtering and delivery through native FSEvents."""
import argparse
from concurrent.futures import ThreadPoolExecutor
from contextlib import ExitStack
import hashlib
import json
from pathlib import Path
import platform
import statistics
import subprocess
import tempfile
import time

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
WATCHER = Path("Sources/CodeRim/Sources/CodexSessionWatcher.swift")
PUBLIC = "14c332b30fd35cd266b40a4f9384b4b065b63707"


def build(folder, arch, archive):
    folder.mkdir()
    source = folder / WATCHER.name
    source.write_bytes((ROOT / WATCHER).read_bytes() if archive else
                       subprocess.check_output(["git", "show", PUBLIC + ":" + str(WATCHER)], cwd=ROOT))
    options = ["-D", "CODERIM_RUST_ACCOUNTING", "-I", ROOT / "Rust/bridge/include", archive] if archive else []
    binary = folder / "watcher"
    subprocess.run(["swiftc", "-target", arch + "-apple-macosx14.0", "-swift-version", "6", "-O", "-whole-module-optimization",
                    "-warnings-as-errors", source, HERE / "main.swift", *options, "-o", binary], check=True)
    return binary


class Host:
    def __init__(self, stack, binary, *args):
        self.proc = subprocess.Popen([binary, *args], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
        stack.callback(self.close)

    def reply(self):
        line = self.proc.stdout.readline()
        if not line:
            raise RuntimeError("watcher exited before replying")
        return json.loads(line)

    def send(self, command):
        payload = json.dumps(command) if isinstance(command, dict) else command
        self.proc.stdin.write(payload + "\n")
        self.proc.stdin.flush()
        return self.reply()

    def close(self):
        self.proc.stdin.close()
        if self.proc.wait(timeout=10):
            raise RuntimeError("watcher host did not exit normally")


def compare_paths(root, hosts):
    roots = [[], ["/"], ["sessions"], ["sessions", "sessions/sub"], ["alias"], ["foreign"],
             ["한글/é"], ["한글/e\u0301"], ["sessions", "한글/é"], ["empty/new", "not-yet"], ["sibling/../sessions"]]
    paths = ["", "sessions", "sessions-a", "sessions/", "sessions/a.txt", "sessions/../sibling/other.jsonl",
             "sessions/sub/a.jsonl", "sessions/unknown", "sibling", "sibling/other.jsonl", "foreign",
             "foreign/other.jsonl", "chain", "chain/sub/a.jsonl", "dangling", "dangling/x", "alias",
             "alias/sub/a.jsonl", "Alias/sub/a.jsonl", "한글/e\u0301/a.jsonl", "한글/é/a.jsonl", "한글/éx",
             "한글/é/\u0301", "한글", "x\ny", "o\0p", "//sessions", "empty/new", "empty/new/nope", "empty/this/../new"]
    paths = [str(root) + "/" + leaf if leaf else str(root) for leaf in paths]
    paths += ["/", "/private", "/tmp", "/nonexistent-ever", str(root / "sessions") + "/../sessions/x"]
    flags = [0, 1, 2, 4, 8, 16, 32, 64, 128, 256, 512, 0x1000, 0xFFFFFFFF, 0x00100000, 0x80200000]
    digest = hashlib.sha256()
    count = 0
    for target in ["sibling", "sessions", "not-yet"]:
        (root / "foreign").unlink()
        (root / "foreign").symlink_to(root / target, target_is_directory=True)
        for names in roots:
            options = {"roots": [str(root / name) for name in names], "paths": paths, "flags": flags}
            reference, candidate = [host.send(options)["bits"] for host in hosts]
            assert candidate == reference, (target, names)
            digest.update(bytes(reference))
            count += len(reference)
    return {"pathAndFlagDecisions": count, "digest": digest.hexdigest()}


def live(root, binaries):
    with ExitStack() as stack:
        procs = [Host(stack, binary, "live", root, root / "alias") for binary in binaries]
        assert all(host.reply() == {"ready": True} for host in procs)
        def counts():
            return [host.send("count")["count"] for host in procs]
        def observed(before):
            until = time.monotonic() + 8
            while time.monotonic() < until:
                now = counts()
                if all(last > first for first, last in zip(before, now)):
                    return now
                time.sleep(.035)
            raise RuntimeError(f"Expected a native event in each process, observed {before} -> {counts()}")
        time.sleep(.6)
        stages = {}
        for action, file in [("creation", root / "sessions/sub/watch.jsonl"),
                             ("changeThroughAlias", root / "alias/sub/watch.jsonl"),
                             ("unrelated", root / "sibling/other.jsonl"),
                             ("deletion", root / "sessions/sub/old.jsonl")]:
            before = counts()
            if action == "deletion":
                file.unlink()
            else:
                file.write_text(action)
            if action == "unrelated":
                time.sleep(.8)
                after = counts()
                assert after == before
            else:
                after = observed(before)
                time.sleep(.5)
            stages[action] = [before, after]
        assert all(host.send("stop")["stopped"] for host in procs)
        return stages


def benchmark(root, hosts):
    results = {}
    for name, path, flags in [("within", "sessions/sub/a.jsonl", 0), ("source", "sessions", 0),
                              ("unrelated", "sibling/other.jsonl", 0), ("recovery", "sibling", 1)]:
        values = [[] for _ in hosts]
        for trial in range(7):
            indices = range(len(hosts))
            for i in (reversed(indices) if trial % 2 else indices):
                sample = hosts[i].send({"roots": [str(root / "sessions")], "paths": [str(root / path)],
                                        "flags": [flags], "repeatCount": 800})
                values[i].append(sample["cpuNs"] / 800)
        results[name] = {"cpuNsPerEvent": values, "medians": [statistics.median(x) for x in values]}
    return results


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--archive", required=True, type=Path)
    parser.add_argument("--arch", default=platform.machine())
    parser.add_argument("--benchmark", action="store_true")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as build_dir, tempfile.TemporaryDirectory(dir=ROOT) as temp, ExitStack() as stack:
        root = Path(temp).resolve()
        for name in ["sessions/sub", "sessions-other", "sibling", "한글/é", "empty/new", "한글/e\u0301x"]:
            (root / name).mkdir(parents=True)
        for name in ["sessions/sub/a.jsonl", "sessions/sub/old.jsonl", "sibling/other.jsonl", "한글/é/a.jsonl"]:
            (root / name).write_text("{}\n")
        for name, target in [("alias", "sessions"), ("foreign", "sibling"), ("chain", "foreign"), ("dangling", "nobody")]:
            (root / name).symlink_to(root / target, target_is_directory=True)
        with ThreadPoolExecutor(max_workers=2) as pool:
            builds = [pool.submit(build, Path(build_dir) / label, args.arch, archive)
                      for label, archive in (("public", None), ("rust", args.archive))]
            binaries = [job.result() for job in builds]
        hosts = [Host(stack, binary, "check") for binary in binaries]
        result = compare_paths(root, hosts)
        result["live"] = live(root, binaries)
        if args.benchmark:
            result["benchmark"] = benchmark(root, hosts)
        print(json.dumps(result))


if __name__ == "__main__":
    main()

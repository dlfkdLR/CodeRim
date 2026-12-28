"""Run the isolated macOS workflow probes. No product tree, UI or user data writes."""
import argparse
import collections
import csv
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile

HERE = Path(__file__).resolve().parent
SRC = HERE.parents[3] / "rust"
BATCH = {
    "tests-recheck": "-p coderim-desktop -p coderim-providers -p coderim-cli --lib --bins "
    "--test process -- engine::tests:: engine::flow:: matrix:: log_sqlite_snapshot "
    "unavailable_arguments doctor_classifies absolute_quota_units mac_width_unicode --test-threads=2",
    "runtime": "-p coderim-runtime -p coderim-contracts --test source_clock --test turn_activity "
    "--test refresh --test comparison --test usage_dashboard --test calendar_boundary "
    "--test v1 -- --test-threads=2",
    "local": "-p coderim-providers -p coderim-claude-bridge --lib --bins --test process "
    "-- --skip matrix:: --test-threads=2",
    "storage": "-p coderim-ingest -p coderim-storage --lib --tests -- --test-threads=2",
    "migration": "-p coderim-mobile -p coderim-migration -p coderim-presentation --lib --tests "
    "-- --test-threads=2",
    "widget": "-p coderim-apple-bridge --lib -- widget::tests:: --test-threads=2",
}
CLI_SHA256 = "d1de475fb9043e836129c172a5ad31230e24902a50eb62234193c6a6ad2137aa"


def test_evidence(logs, out):
    cases = []
    for name in BATCH:
        for line in (logs / (name + ".log")).read_text().splitlines():
            if line.strip().startswith("Running "):
                target = re.search(r"Running (.*?) \(.*/(coderim[-_][a-z_-]+)/[^/]+/out/", line)
                if not target:
                    target = re.search(r"Running (.*?) \(.*/(coderim[-_][a-z_-]+)-[a-f0-9]+\)", line)
            if line.startswith("test ") and line.endswith(" ... ok"):
                assert target, line
                cases.append((target[2], target[1], line[5:-7]))
    assert len(cases) == len(set(cases)) == 478, len(cases)
    with (out / "tests.tsv").open("w") as file:
        file.write("package\ttarget\ttest\n")
        for row in sorted(cases):
            file.write("\t".join(row) + "\n")
    print(collections.Counter(row[0] for row in cases))
    times = re.findall(r"isolated activity (Manual|Automatic) (Running|Done) "
                       r"elapsed=([\d.]+)(ms|s|µs) file_signal=(true|false)",
                       (logs / "timings.log").read_text())
    assert len(times) == 30
    with (out / "timings.csv").open("w", newline="") as file:
        writer = csv.writer(file, lineterminator="\n")
        writer.writerow(["run", "cadence", "stage", "elapsed_ms", "file_signal"])
        for i, (mode, phase, elapsed, unit, signal) in enumerate(times):
            assert phase == ("Done" if i % 3 == 2 else "Running")
            duration = float(elapsed) * {"s": 1000, "ms": 1, "µs": 0.001}[unit]
            writer.writerow([i // 6 + 1, mode, ("start", "output", "done")[i % 3],
                             f"{duration:.6f}", signal])


def card_evidence(logs, out):
    def yn(value):
        return "예" if value else "아니요"

    cards = json.loads((logs / "card-probe.json").read_text())
    assert len({card["id"] for card in cards}) == 70
    assert sum(len(card["readings"]) for card in cards) == 181
    assert sum(card["privacy_dashes"] for card in cards) == 64
    with (out / "readings.csv").open("w", newline="") as file:
        writer = csv.writer(file, lineterminator="\n")
        writer.writerow(["번호", "ID", "서비스", "상태", "대표 창", "한국어 요약", "카드 순서",
                         "측정 ID", "제목", "한국어 상세", "사용률 퍼센트", "단위", "리셋 표시",
                         "공유 중 이 수치 숨김", "추가 한도 끌 때 이 행 유지", "계정 동작", "카드 새로고침",
                         "잔여율 선택 후 카드 문구"])
        for n, card in enumerate(cards, 1):
            assert sum(r["essential"] for r in card["readings"]) == card["extra_off"] == 1
            assert sum(r["hidden"] for r in card["readings"]) == card["privacy_dashes"]
            for i, r in enumerate(card["readings"], 1):
                writer.writerow([n, card["id"], card["label"], card["state"], card["headline"],
                                 card["summary"], i, r["id"], r["title"], r["reading"],
                                 r["pct"], r["unit"], yn(r["reset"]), yn(r["hidden"]),
                                 yn(r["essential"]), yn(card["account"]), yn(card["refresh"]),
                                 r["remaining_reading"]])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("new_output", type=Path)
    parser.add_argument("--app", type=Path, help="Use the audited Preview command-line helper only")
    args = parser.parse_args()
    if sys.platform != "darwin" or not __debug__:
        parser.error("Run with Python 3 on macOS, without -O.")
    helper = None
    if args.app:
        helper = args.app.resolve() / "Contents/Helpers/coderim-preview"
        if hashlib.sha256(helper.read_bytes()).hexdigest() != CLI_SHA256:
            parser.error("CLI differs from the reviewed binary. Omit --app for source checks.")
    out = args.new_output.resolve()
    out.mkdir(mode=0o700)
    with tempfile.TemporaryDirectory(prefix="coderim-features-") as temp:
        root = Path(temp).resolve()
        for folder in ["home", "tmp", "fixtures"]:
            (root / folder).mkdir()
        env = dict(PATH=os.environ["PATH"], HOME=str(root / "home"), TMPDIR=str(root / "tmp"),
                   CARGO_HOME=os.getenv("CARGO_HOME", str(Path.home() / ".cargo")),
                   RUSTUP_HOME=os.getenv("RUSTUP_HOME", str(Path.home() / ".rustup")),
                   CARGO_TARGET_DIR=str(root / "target"), CARGO_NET_OFFLINE="true",
                   CARGO_PROFILE_TEST_DEBUG="0", LC_ALL="en_US.UTF-8")
        work = root / "rust"
        shutil.copytree(SRC, work, ignore=shutil.ignore_patterns("target", "node_modules", ".git"))
        # Contracts and compatibility tests use checked-in cross-platform reference files.
        for rel in ["Windows/src/CodeRim.Core/Resources/providers.json",
                    "Sources/CodeRimShared/CompanionProviderID.swift", "website/providers.js"]:
            (root / rel).parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(SRC.parent / rel, root / rel)
        for rel in ["Windows/src/CodeRim.Windows/Assets/ProviderLogos", "website/assets/providers",
                    "Tests/Fixtures", "docs/providers", "docs/ko/providers"]:
            shutil.copytree(SRC.parent / rel, root / rel)

        def cargo(name, args, **extra):
            print(name, flush=True)
            with (out / (name + ".log")).open("a") as log:
                subprocess.run(["cargo", "test", "--locked", "--offline", "-j", "3", *args.split()],
                               cwd=work, env={**env, **extra}, check=True,
                               stdout=log, stderr=subprocess.STDOUT)

        for name, flags in BATCH.items():
            cargo(name, flags)
        for _ in range(5):
            cargo("timings", "-p coderim-desktop --bin coderim-desktop -- "
                  "engine::tests::session_jumps::live_mac_log_updates_preserve_long_turn_and_one_completion "
                  "--exact --nocapture")
        test_evidence(out, out)
        cargo("matrix", "-p coderim-providers --lib -- matrix::desktop_catalog_projections --exact",
              CODERIM_CATALOG_FIXTURE_DIR=str(root / "fixtures"))
        for name in ["flow.rs", "tests/conversation.rs", "tests/monitoring.rs", "tests/usage_dashboard.rs"]:
            with (work / "apps/desktop/src/engine" / name).open("a") as file:
                file.write("\n" + (HERE / "probes" / Path(name).name).read_text())
        cargo("probes", "-p coderim-desktop --bin coderim-desktop -- recheck_mac --test-threads=1",
              FEATURE_EVIDENCE=str(root))
        assert "5 passed; 0 failed" in (out / "probes.log").read_text()
        card_evidence(root, out)
        if helper:
            subprocess.run([sys.executable, "-B", HERE / "probes/cli.py", root, helper],
                           cwd=root, env=env, check=True)
        else:
            print("CLI binary check skipped. Pass --app to test the reviewed helper.")


if __name__ == "__main__":
    main()

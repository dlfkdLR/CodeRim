#!/usr/bin/env python3
"""Replay a child source and recover a damaged watermark with real offline Universal app builds."""
import argparse
import hashlib
import json
from pathlib import Path
import sqlite3
import subprocess
import sys
import tempfile

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
import check_macos_data_rollback as rollback
from check import image, meta, token, usage


def append(file, rows):
    with file.open("ab") as output:
        for record in rows:
            output.write(record + b"\n")


def snapshot(path):
    with sqlite3.connect(path.as_uri() + "?mode=ro", uri=True) as db:
        details = db.execute("""SELECT session_id, parent_session_id, inherits_history,
            inherited_history_end_ordinal, history_replay_complete, image_attachment_count,
            model, generation FROM parsing_state""").fetchall()
        events = db.execute("""SELECT event_key,input_tokens,high_context_pricing,source_position FROM usage_events
                               ORDER BY source_position""").fetchall()
        evidence = db.execute("SELECT source,position,observed_at FROM partial_evidence ORDER BY position").fetchall()
    return {"details": details, "events": events, "evidence": evidence}


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("reference", type=Path)
    p.add_argument("candidate", type=Path)
    p.add_argument("output", type=Path)
    args = p.parse_args()
    report = {}
    with tempfile.TemporaryDirectory(dir="/private/tmp", prefix="coderim-ledger-db-") as name:
        work = Path(name)
        bundles = {}
        for key, bundle in (("reference", args.reference), ("candidate", args.candidate)):
            target = work/key/"CodeRim.app"
            target.parent.mkdir()
            subprocess.run(["ditto", bundle, target], check=True)
            subprocess.run(["codesign", "--verify", "--deep", "--strict", target], check=True)
            exe = target/"Contents/MacOS/CodeRim"
            digest = hashlib.sha256(exe.read_bytes()).hexdigest()
            if key == "reference" and digest != rollback.STABLE_EXECUTABLE_SHA256:
                raise ValueError("Unexpected reference executable")
            if key == "candidate":
                for arch in ("arm64", "x86_64"):
                    symbols = subprocess.check_output(["nm", "-gU", "-arch", arch, exe], text=True)
                    if not any(line.endswith(" _cr_codex_ledger_consume") for line in symbols.splitlines()):
                        raise ValueError(f"Missing importer in {arch}")
            report[key + "Sha256"] = digest
            bundles[key] = target
        home = work/"profile"
        source = home/".codex/sessions/child.jsonl"
        source.parent.mkdir(parents=True)
        (home/"Library/Application Support").mkdir(parents=True)
        (work/"tmp").mkdir()
        (work/"fixture.sb").write_text(rollback.PROFILE)
        db = home/"Library/Application Support/CodexMeter/CodexMeter.sqlite"
        def sample(n, difference, ordinal, second):
            return token(usage(n, output=0), usage(difference, output=0), ordinal, second)
        phases = [
            ("stable", "reference",
             [meta(parent_thread_id="parent", subagent_history_start_ordinal=2), sample(1000, 1000, 1, 1),
              image(2, 1), sample(1300, 300, 3, 2), image(4, 2), token(None, None, 5, 3)],
             [300],1300,2,1),
            ("upgrade", "candidate",
             [meta(id="replayed"), image(2, 3), sample(1500, 200, 2, 3), sample(1550, 50, 3, 4), image(4, 4)],
             [300,50],1550,4,1),
            ("rollback", "reference", [sample(1560, 10, 7, 5)], [300,50,10],1560,4,1),
            ("damaged-recovery", "candidate",
             [sample(1560, 0, 8, 5), token(None, usage(4), 9, 6), sample(1600, 40, 10, 7),
              sample(1604, 4, 11, 8)], [300,50,10,4],1604,4,2),
            ("reopen-recovered", "reference", [sample(1609, 5, 12, 9)], [300,50,10,4,5],1609,4,2)]
        history = []
        stable_id = hashlib.sha256(b"child").hexdigest()
        parent_id = hashlib.sha256(b"parent").hexdigest()
        previous_evidence = []
        for phase, key, additions, expected, water, images, evidence in phases:
            if phase == "damaged-recovery":
                with sqlite3.connect(db) as damaged:
                    count = damaged.execute("UPDATE session_counters SET input_tokens=-1").rowcount
                    if count != 1: raise ValueError("Expected one disposable watermark")
            append(source, additions)
            result = rollback.run_app(bundles[key], work, home, db, expected, source.stat().st_size, watermark=water)
            details = snapshot(db)
            if (len(details["details"]) != 1 or details["details"][0][:7] !=
                    (stable_id,parent_id,1,2,1,images,"gpt-5.5") or len(details["evidence"]) != evidence):
                raise ValueError(f"{phase} lost child replay, image, model or partial evidence: {details}")
            if details["events"][:len(history)] != history or details["evidence"][:len(previous_evidence)] != previous_evidence:
                raise ValueError(f"{phase} rewrote existing identities or partial evidence")
            history = details["events"]
            previous_evidence = details["evidence"]
            report[phase] = {**result, **details}
        args.output.write_text(json.dumps(report, indent=2) + "\n")


if __name__ == "__main__":
    main()

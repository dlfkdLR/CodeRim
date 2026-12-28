#!/usr/bin/env python3
"""Invisible macOS CADisplayLink probe. No capture of pixels or global input."""
import argparse
import csv
import math
import os
import shutil
from pathlib import Path
from statistics import median

from motion import HERE, RUST, capture, run, write_csv


def replace(path, old, new):
    source = path.read_text()
    assert source.count(old) == 1, old
    path.write_text(source.replace(old, new))


def build(work):
    dest = work / "rust"
    shutil.copytree(RUST, dest, ignore=shutil.ignore_patterns("target", ".build", "__pycache__"))
    mac = dest / "platform/macos"
    replace(mac / "Cargo.toml", '"std", "CADisplayLink"', '"std", "CABase", "CADisplayLink"')
    replace(mac / "Cargo.toml", '"NSRunLoop", "NSString"', '"NSRunLoop", "NSDate", "NSString"')
    native = mac / "src/native/notch.rs"
    tick = "fn frame_tick(&self,link:&CADisplayLink) {"
    draw = "fn draw(&self,dirty:NSRect) {"
    rect = "self.surface.setNeedsDisplayInRect(rect.into());"
    rate = "if link.preferredFrameRateRange() != preferred {"
    replace(native, tick, tick + "\n            if cadence::dispatch(self, link) { return; }")
    replace(native, draw, draw + "\n            let _painting = cadence::drawing(self);")
    replace(native, rect, rect + "\n            cadence::requested();")
    reset = "self.surface.ivars().replace(None);"
    replace(native, reset, reset + "\n        cadence::cleared();")
    replace(native, rate, "let preferred = cadence::rate(preferred);\n        " + rate)
    shutil.copy(HERE / "display_link.rs", mac / "src/native/notch/cadence.rs")
    for file, code in [
        (native, "mod cadence; pub use cadence::run_display_link;"),
        (mac / "src/native/mod.rs", "pub use notch::run_display_link;"),
        (mac / "src/lib.rs", "pub use native::run_display_link;"),
        (mac / "examples/display_link.rs", "fn main(){coderim_macos::run_display_link()}"),
    ]:
        with file.open("a") as stream:
            stream.write("\n" + code + "\n")
    run("cargo", "build", "--offline", "--locked", "-p", "coderim-macos", "--example",
        "display_link", cwd=dest, env=dict(os.environ, CARGO_TARGET_DIR=str(dest / "target")))
    return dest / "target/debug/examples/display_link"


RUN = (
    "run source requested_hz scene stop_reason width_pt height_pt scale max_hz "
    "screen_min_ms screen_max_ms range_min_hz range_max_hz preferred_hz elapsed_ms "
    "callbacks requests draw_rect_calls link_before_stop observed_after_stop_ms "
    "callbacks_after_stop requests_after_stop draws_after_stop link_after_stop panel_visible clear_requests"
).split()
TICK = (
    "run i arrival_ms timestamp_ms target_timestamp_ms duration_ms last_display_update_ms "
    "finished_ms requests link_after_tick paused panel_visible after_stop"
).split()
DRAW = (
    "run i draw_started_ms draw_finished_ms callbacks_so_far requests_so_far clears_so_far "
    "panel_visible after_stop"
).split()


def percentile95(data):
    return sorted(data)[math.ceil(0.95 * len(data)) - 1]


def periods(ticks, field):
    values = [float(t[field]) for t in ticks if t[field]]
    return [b - a for a, b in zip(values, values[1:])]


def gaps(deltas, period):
    # This estimates empty slots in the observed callback stream. A different
    # cadence from the request is reported separately, not counted as loss.
    return [max(0, math.floor(delta / period + 0.5) - 1) for delta in deltas]


def summary(run, ticks):
    valid = [t for t in ticks if t["after_stop"] == "false"]
    assert len(valid) == int(run["callbacks"])
    assert len(ticks) - len(valid) == int(run["callbacks_after_stop"])
    assert sum(int(t["requests"]) for t in valid) == int(run["requests"])
    assert run["panel_visible"] == "false" and all(t["panel_visible"] == "false" for t in ticks)
    assert run["link_after_stop"] == "false"
    delta = periods(valid, "arrival_ms")
    targets = periods(valid, "target_timestamp_ms")
    stamps = periods(valid, "timestamp_ms")
    display = periods(valid, "last_display_update_ms")
    costs = [float(t["finished_ms"]) - float(t["arrival_ms"]) for t in valid]
    targets_known = [t for t in valid if t["target_timestamp_ms"]]
    # Use the target interval that Core Animation actually delivered.
    period = median(targets) if targets and median(targets) > 0 else None
    missing = gaps(targets, period) if period else []
    stalls = gaps(delta, period) if period else []
    fields = {
        "first_callback_ms": float(valid[0]["arrival_ms"]) if valid else None,
        "callback_hz": 1000 * len(delta) / sum(delta) if delta else None,
        "arrival_median_ms": median(delta) if delta else None,
        "arrival_p95_ms": percentile95(delta) if delta else None,
        "arrival_max_ms": max(delta) if delta else None,
        "timestamp_median_ms": median(stamps) if stamps else None,
        "target_median_ms": period,
        "target_max_ms": max(targets) if targets else None,
        "framebuffer_sample_median_ms": median(display) if display else None,
        "framebuffer_repeated": sum(t == 0 for t in display) if display else None,
        "target_empty_slots": sum(missing) if missing else None,
        "max_target_empty_run": max(missing) if missing else None,
        "long_callback_intervals": sum(n > 0 for n in stalls) if stalls else None,
        "max_arrival_empty_run": max(stalls) if stalls else None,
        "callback_past_target": sum(float(t["arrival_ms"]) > float(t["target_timestamp_ms"])
                                    for t in targets_known) if targets_known else None,
        "no_request_callbacks": sum(int(t["requests"]) == 0 for t in valid),
        "paused_callbacks": sum(t["paused"] == "true" for t in valid),
        "handler_p95_ms": percentile95(costs) if costs else None,
    }
    run.update({k: "" if v is None else round(v, 6) for k, v in fields.items()})


def draw_summary(run, ticks, draws):
    valid = [d for d in draws if d["after_stop"] == "false"]
    assert len(valid) == int(run["draw_rect_calls"])
    assert len(draws) - len(valid) == int(run["draws_after_stop"])
    assert all(d["panel_visible"] == "false" for d in draws)
    # A draw without a new dirty rectangle may be the setup or final clear.
    pending = 0
    requested = []
    for d in valid:
        count = int(d["requests_so_far"])
        if count > pending:
            requested.append(d)
        pending = count
    periods_ms = periods(requested, "draw_started_ms")
    latest = []
    slack = []
    batches = 0
    last = 0
    for d in requested:
        now = int(d["callbacks_so_far"])
        if now:
            latest.append(float(d["draw_started_ms"]) - float(ticks[now - 1]["arrival_ms"]))
            if ticks[now - 1]["target_timestamp_ms"]:
                slack.append(float(ticks[now - 1]["target_timestamp_ms"]) - float(d["draw_finished_ms"]))
            if sum(int(t["requests"]) > 0 for t in ticks[last:now]) > 1:
                batches += 1
        last = now
    durations = [float(d["draw_finished_ms"]) - float(d["draw_started_ms"]) for d in requested]
    fields = {
        "draws_with_new_requests": len(requested),
        "draws_after_multiple_requesting_ticks": batches,
        "requested_draw_median_ms": median(periods_ms) if periods_ms else None,
        "requested_draw_max_ms": max(periods_ms) if periods_ms else None,
        "last_callback_to_draw_start_p95_ms": percentile95(latest) if latest else None,
        "requested_draw_duration_p95_ms": percentile95(durations) if durations else None,
        "draw_finished_past_last_target": sum(t < 0 for t in slack) if slack else None,
    }
    run.update({k: "" if v is None else round(v, 6) for k, v in fields.items()})


def analyze(work):
    runs, ticks, draws = [], [], []
    groups = {"run": (RUN, runs), "tick": (TICK, ticks), "draw": (DRAW, draws)}
    with (work / "raw.csv").open() as source:
        for kind, *values in csv.reader(source):
            names, dest = groups[kind]
            dest.append(dict(zip(names, values, strict=True)))
    assert len(runs) == len({r["run"] for r in runs}) == 10
    for row in runs:
        events = [t for t in ticks if t["run"] == row["run"]]
        paints = [d for d in draws if d["run"] == row["run"]]
        summary(row, events)
        draw_summary(row, events, paints)
        print(row["run"], row["callbacks"], "callbacks", row["callback_hz"], "Hz",
              row["requests"], "requests", row["draw_rect_calls"], "draws",
              row["target_empty_slots"], "empty target slots", row["stop_reason"])
    write_csv(work / "display-link.csv", runs)
    if ticks:
        write_csv(work / "display-ticks.csv", ticks)
    if draws:
        write_csv(work / "display-draws.csv", draws)
    for row in runs:
        assert row["callbacks_after_stop"] == row["requests_after_stop"] == "0", row
        assert row["stop_reason"] != "timeout", row


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("work", type=Path, help="New temporary output directory")
    parser.add_argument("--analyze", action="store_true", help="Analyze an existing raw.csv")
    args = parser.parse_args()
    workspace = args.work.resolve()
    if not args.analyze:
        workspace.mkdir()
        capture(workspace, build(workspace), output=workspace / "raw.csv")
    analyze(workspace)

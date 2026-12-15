"""Compare native WPF account, settings, session and analytics views on a disposable Windows runner."""
import argparse
import hashlib
import json
import math
import os
import re
import shutil
import struct
import subprocess
import time
import zlib
from concurrent.futures import ThreadPoolExecutor
from datetime import datetime, timezone
from pathlib import Path


FILES = Path("Windows/src/CodeRim.Windows/Views")
HERE = Path(__file__).resolve().parent
SESSION_END = "windows-analytics-session-list-end"
SESSION_WIDE = "windows-analytics-session-list-wide"
DENSE_SESSION = "session-detail-dense"
DENSE_TIMELINE = "windows-analytics-dense-timeline"
CONNECTION_VIEWS = ("connection-clawrouter", "connection-openrouter")
VIEWS = (
    "normal-general", "normal-notch", "normal-providers", "normal-codex", "normal-diagnostics", "normal-about",
    *CONNECTION_VIEWS,
    "min-dark-general", "min-dark-usage", "min-dark-providers", "min-dark-notch",
    "min-light-general", "min-light-usage", "min-light-providers", "min-light-notch",
    "analytics-selected", "session-detail", DENSE_SESSION,
    "windows-analytics-project-list-end", SESSION_END, SESSION_WIDE,
    "windows-analytics-task-titles", "windows-analytics-project-titles",
    DENSE_TIMELINE,
)


def replace_once(path, old, new):
    text = path.read_text(encoding="utf-8-sig")
    if text.count(old) != 1:
        raise RuntimeError(f"Unexpected source boundary in {path.name}")
    path.write_text(text.replace(old, new), encoding="utf-8")


def prepare(source, work, rust_library):
    isolated = work / "source"
    for path in ["Windows/src", "Sources/CodeRim/Resources/ProviderScripts"]:
        shutil.copytree(source / path, isolated / path, ignore=shutil.ignore_patterns("bin", "obj"))
    for name in ["Directory.Build.props", "Directory.Build.targets"]:
        if (source / "Windows" / name).is_file():
            shutil.copy2(source / "Windows" / name, isolated / "Windows" / name)
    if rust_library:
        (isolated / "Rust").mkdir()
        shutil.copy2(source / "Rust/THIRD-PARTY-NOTICES.txt", isolated / "Rust")
    views = isolated / FILES
    shutil.copy2(HERE.parents[1] / "src/CodeRim.Windows/Views/NativeSmoke.Compositor.cs", views)
    shutil.copy2(HERE.parents[1] / "src/CodeRim.Windows/Views/NativeSmoke.DenseTimeline.cs", views)
    shutil.copy2(HERE / "SourceViews.fixture", views / "NativeSmoke.ControlledViews.cs")
    # Match the original preview event times (images, sessions and quota resets).
    # Only the isolated source's synthetic seed receives this clock.
    store = isolated / "Windows/src/CodeRim.Windows/ViewModels/DashboardStore.cs"
    text = store.read_text(encoding="utf-8-sig")
    start = text.index("    private void SeedPreview(bool publishLocal = true)\n    {")
    end = text.index("\n    }", start)
    old = text[start:end]
    if old.count("DateTimeOffset.Now") < 5:
        raise RuntimeError("Unexpected preview clock")
    new = old.replace("DateTimeOffset.Now", "fixtureNow").replace(
        "    {", """    {
        var fixtureNow = Environment.GetEnvironmentVariable("CODERIM_FIXTURE_SEED_CLOCK") is string timestamp
            ? DateTimeOffset.Parse(timestamp, System.Globalization.CultureInfo.InvariantCulture).ToLocalTime()
            : DateTimeOffset.Now;""", 1)
    replace_once(store, old, new)
    entry = views / "NativeSmoke.cs"
    head = "internal static async Task RunAsync(DashboardWindow dashboard, NotchWindow notch, DashboardStore store, AppSettingsStore settings, string output)\n    {"
    replace_once(entry, head, head + '''
        if (Path.GetFileName(output) == "controlled-views-fixture.png")
        {
            await ControlledViews(dashboard, store, settings, Path.GetDirectoryName(Path.GetFullPath(output))!);
            return;
        }
        if (Path.GetFileName(output) == "controlled-source-fixture.png")
        {
            var target = Path.GetDirectoryName(Path.GetFullPath(output))!;
            Directory.CreateDirectory(target);
            await ProfileHistoryRegression(settings, new CredentialVault(), target);
            return;
        }
''')
    lists = views / "NativeSmoke.AnalyticsLists.cs"
    replace_once(lists, "var now = DateTimeOffset.Now;", """var now = DateTimeOffset.Parse(
                Environment.GetEnvironmentVariable("CODERIM_FIXTURE_SEED_CLOCK")!,
                CultureInfo.InvariantCulture).ToLocalTime();""")
    replace_once(lists, "Capture(viewport, Path.Combine(directory, capture));", """var target = Path.Combine(directory, Path.GetFileNameWithoutExtension(capture));
                var area = SystemParameters.WorkArea;
                window.Left = area.Left + Math.Max(0, (area.Width - window.ActualWidth) / 2);
                window.Top = area.Top + Math.Max(0, (area.Height - window.ActualHeight) / 2);
                window.Activate();
                await Idle();
                if (Path.GetFileName(target) is "windows-analytics-session-list-end" or "windows-analytics-session-list-wide")
                {
                    window.UpdateLayout();
                    var visible = row.TransformToAncestor(viewport).TransformBounds(new Rect(row.RenderSize));
                    var peer = System.Windows.Automation.Peers.UIElementAutomationPeer.CreatePeerForElement(row)
                        ?? throw new InvalidOperationException("Missing final row accessibility peer");
                    Require(Math.Abs(viewport.VerticalOffset - viewport.ScrollableHeight) <= .1
                        && visible.Top >= -.1 && visible.Bottom <= viewport.ActualHeight + .1
                        && peer.GetAutomationId() == id && row.Focusable, "Session list did not reach its keyboard-accessible final row");
                    var tooltips = Descendants<TextBlock>(row).Select(text => text.ToolTip).OfType<string>().ToArray();
                    Require(tooltips.Length > 0, "Session row tooltip content is missing.");
                    var visibleRows = Rows("session").Select(button => (button,
                        bounds: button.TransformToAncestor(viewport).TransformBounds(new Rect(button.RenderSize))))
                        .Where(item => item.bounds.Top < viewport.ActualHeight && item.bounds.Bottom > 0)
                        .Select(item => new
                        {
                            id = AutomationProperties.GetAutomationId(item.button), name = AutomationProperties.GetName(item.button),
                            item.button.IsMouseOver, item.bounds.X, item.bounds.Y, item.bounds.Width, item.bounds.Height,
                            labels = Descendants<TextBlock>(item.button).Select(label => label.Text).ToArray()
                        }).ToArray();
                    Require(visibleRows.Any(item => item.id == id), "Missing visible final session.");
                    File.WriteAllText(Path.Combine(target, "row-layout.json"), JsonSerializer.Serialize(new
                    {
                        id = peer.GetAutomationId(), name = peer.GetName(), row.Focusable, tooltips, visibleRows,
                        visible.X, visible.Y, visible.Width, visible.Height, viewport.VerticalOffset,
                        viewport.ScrollableHeight, viewport.ViewportHeight
                    }));
                }
                await OfferCompositorWindow(window, target);""")
    replace_once(lists, '            await Click("usage.destination.projects");', '''            var timings = new Dictionary<string, List<object>>();
            void Measure(string key, Action work)
            {
                var before = GC.GetAllocatedBytesForCurrentThread();
                var start = System.Diagnostics.Stopwatch.GetTimestamp();
                work(); window.UpdateLayout();
                var elapsed = System.Diagnostics.Stopwatch.GetElapsedTime(start).TotalNanoseconds;
                var bytes = GC.GetAllocatedBytesForCurrentThread() - before;
                if (!timings.TryGetValue(key, out var samples)) timings.Add(key, samples = []);
                samples.Add(new { elapsed, bytes });
            }
            void Open(string destination)
            {
                var button = FindButton("usage.destination." + destination);
                button.RaiseEvent(new RoutedEventArgs(System.Windows.Controls.Primitives.ButtonBase.ClickEvent));
            }
            Measure("projects-first", () => Open("projects"));
            await Idle();''')
    replace_once(lists, '            await Click("usage.destination.sessions");', '''            // Start before the list opens, so neither scrolling nor resizing can put
            // a row under the runner pointer. Keep placement out of the measurements.
            await WithNeutralSessionPointer(window, -SystemParameters.CaptionHeight / 2, CheckSessions);
            async Task CheckSessions()
            {
            Measure("sessions-first", () => Open("sessions"));
            await Idle();''')
    replace_once(lists, '            await End("usage.project.project-0",', '''            for (int sample = 0; sample < 7; sample++) Measure("projects-refresh", pane.Update);
            await End("usage.project.project-0",''')
    replace_once(lists, '            filter.Text = ""; await Idle(); Continuous("session", 121);', '''            for (int sample = 0; sample < 7; sample++)
            {
                Measure("sessions-search-all", () => filter.Text = "");
                Continuous("session", 121);
                Measure("sessions-search-one", () => filter.Text = "Task 120");
                Continuous("session", 1);
            }
            File.WriteAllText(Path.Combine(directory, "windows-entity-costs.json"), JsonSerializer.Serialize(timings));
            filter.Text = ""; await Idle(); Continuous("session", 121);''')
    wide = '            await End("usage.session.session-120", "windows-analytics-session-list-wide.png");'
    replace_once(lists, wide, wide + "\n            }")
    labels = views / "NativeSmoke.AnalyticsLabels.cs"
    replace_once(labels, "DateTimeOffset.Now.AddMinutes(-1)", """DateTimeOffset.Parse(
                Environment.GetEnvironmentVariable("CODERIM_FIXTURE_SEED_CLOCK")!,
                System.Globalization.CultureInfo.InvariantCulture).ToLocalTime().AddMinutes(-1)""")
    replace_once(labels, 'Width = 410, Height = 740, Title = "Analytics title fixture"',
                 'Width = 410, Height = 590, Title = "Analytics title fixture"')
    anchor = "window.Show(); await Idle();"
    replace_once(labels, anchor, anchor + """
            async Task OfferLabels(string name)
            {
                var area = SystemParameters.WorkArea;
                window.Left = area.Left + Math.Max(0, (area.Width - window.ActualWidth) / 2);
                window.Top = area.Top + Math.Max(0, (area.Height - window.ActualHeight) / 2);
                window.Activate();
                await Idle();
                await OfferCompositorWindow(window, Path.Combine(directory, name));
            }""")
    for name in ("windows-analytics-task-titles", "windows-analytics-project-titles"):
        replace_once(labels, f'Capture(pane, Path.Combine(directory, "{name}.png"));', f'await OfferLabels("{name}");')
    history = views / "NativeSmoke.ProfileHistory.cs"
    anchor = '            Capture(window, Path.Combine(directory, "windows-account-history-overview.png"));'
    replace_once(history, anchor, '''            if (File.Exists(Path.Combine(directory, "account-compositor.request")))
            {
                File.WriteAllText(Path.Combine(directory, "account-metrics.json"), JsonSerializer.Serialize(new
                {
                    localToday = expectedToday, displayedToday = todayMetric.DisplayedValue,
                    formattedToday = todayMetric.Text, accountLifetime = profile.Snapshot?.Lifetime
                }));
                var area = SystemParameters.WorkArea;
                window.Left = area.Left + Math.Max(0, (area.Width - window.ActualWidth) / 2);
                window.Top = area.Top + Math.Max(0, (area.Height - window.ActualHeight) / 2);
                window.Activate();
                await Idle();
                await OfferCompositorWindow(window, directory);
                return;
            }
''' + anchor)
    # Compile a stub for every physical screen read in the old test code. A missing
    # fixture marker cannot fall through and write an unrestricted screen bitmap.
    capture = views / "NativeSmoke.ScreenCapture.cs"
    text = capture.read_text(encoding="utf-8-sig")
    text, count = re.subn(r"graphics\.CopyFromScreen\([^;]+;", "ForbidSourceScreenRead();", text)
    if count != 1:
        raise RuntimeError("Unexpected screen-copy implementation")
    capture_stub = views / "NativeSmoke.ControlledSource.cs"
    capture_stub.write_text(
        "namespace CodeRim.Windows.Views;\ninternal static partial class NativeSmoke {\n"
        '  private static void ForbidSourceScreenRead() => throw new System.InvalidOperationException("Unexpected desktop read");\n'
        "}\n", encoding="utf-8")
    capture.write_text(text, encoding="utf-8")
    project = isolated / "Windows/src/CodeRim.Windows/CodeRim.Windows.csproj"
    cmd = ["dotnet", "build", str(project), "-c", "Release", "-o", str(work / "app")]
    if rust_library:
        cmd += ["-p:CodeRimRustAccounting=true", f"-p:CodeRimRustAccountingLibrary={rust_library}"]
    subprocess.run(cmd, check=True)


def settled_session_frame(capture):
    # Hold the same window and scroll position. Each surface must repeat its OWN
    # pixels, independent of the other surface or the other application version.
    history = []
    geometry = None
    saw_desktop = False
    settled = False
    for _ in range(4):
        receipt = capture()
        frame = receipt.get("independent", {}).get("bgraSha256")
        backing = receipt.get("backing", {})
        status = backing.get("status")
        desktop = backing.get("physicalBgrSha256")
        bounds = tuple(receipt.get(k) for k in ("X", "Y", "Width", "Height"))
        sample = {"frame": frame, "desktop": desktop, "status": status, "different": backing.get("different"),
                  "differentBounds": backing.get("differentBounds"), "frameReceivedAt": receipt.get("frameReceivedAt"),
                  "screenReadAt": backing.get("screenReadAt")}
        history.append(sample)
        if (not frame or receipt.get("fullClient") is not True or None in bounds
                or (geometry is not None and bounds != geometry)):
            break
        if desktop:
            if (status != "controlled-frame-compared" or
                    not all(backing.get(k, {}).get("Complete") and backing[k].get("Target", 0) > 0
                            for k in ("before", "after"))):
                break
            saw_desktop = True
        elif saw_desktop or status != "fixture-not-visible":
            break
        geometry = bounds
        if len(history) >= 2 and all(history[-2][k] == sample[k] for k in ("frame", "desktop", "status")):
            settled = True
            break
    return {**receipt, "captureSettled": settled, "captureSamples": history}


def save_owned_png(directory, receipt, destination):
    # Only the validated HWND WGC item supplies these bytes. The desktop probe
    # returns a digest and counts and never writes a physical screen bitmap.
    raw = (directory / "owned-frame.bgra").read_bytes()
    width, height = receipt["Width"], receipt["Height"]
    if len(raw) != width * height * 4 or hashlib.sha256(raw).hexdigest() != receipt["independent"]["bgraSha256"]:
        raise RuntimeError("Inconsistent synthetic window pixels for PNG")
    stride = width * 4
    scanline = bytearray(stride + 1)  # PNG filter byte followed by RGBA.
    compressor = zlib.compressobj()
    compressed = bytearray()
    for offset in range(0, len(raw), stride):
        row = raw[offset:offset + stride]
        scanline[1:] = row
        scanline[1::4], scanline[3::4] = row[2::4], row[0::4]
        compressed.extend(compressor.compress(scanline))
    compressed.extend(compressor.flush())

    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))

    destination.parent.mkdir(exist_ok=True)
    destination.write_bytes(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">2I5B", width, height, 8, 6, 0, 0, 0))
                            + chunk(b"IDAT", compressed) + chunk(b"IEND", b""))


def valid_process_samples(receipts, pid):
    first_offer = next(iter(receipts.values()), {}).get("launchToFirstWindowOfferMs")
    if type(first_offer) not in (float, int) or not 0 < first_offer < float("inf"):
        return False
    previous_cpu = previous_peak = 0
    max_counter = (1 << 63) - 1
    for frame in receipts.values():
        sample = frame.get("fixtureProcess")
        if (frame.get("status") != "compositor-owned-frame" or not isinstance(sample, dict)
                or type(sample.get("pid")) is not int or sample["pid"] != pid):
            return False
        cpu, current, peak = (sample.get(key) for key in ("cpuTicks100ns", "workingSetBytes", "peakWorkingSetBytes"))
        if not all(type(value) is int and 0 <= value <= max_counter for value in (cpu, current, peak)):
            return False
        if cpu < previous_cpu or current <= 0 or peak < max(current, previous_peak):
            return False
        previous_cpu, previous_peak = cpu, peak
    return True


def run(version, work, probe, seed_clock=None):
    batch = seed_clock is not None
    output = work / ("views" if batch else "observed")
    output.mkdir()
    directories = {view: output / view for view in VIEWS} if batch else {"account": output}
    for directory in directories.values():
        directory.mkdir(exist_ok=True)
        (directory / "account-compositor.request").touch()
    entry = "controlled-views-fixture.png" if batch else "controlled-source-fixture.png"
    env = os.environ.copy()
    env.pop("CODERIM_FIXTURE_SEED_CLOCK", None)
    if seed_clock:
        env["CODERIM_FIXTURE_SEED_CLOCK"] = seed_clock
    launched = time.monotonic_ns()
    fixture = subprocess.Popen([str(work / "app/CodeRim.exe"), "--smoke-test", "--capture", str(output / entry)],
                               env=env)
    receipts = {name: {"status": "fixture-not-reached"} for name in directories}
    error = None
    first_view = next(iter(directories))
    try:
        for view, directory in directories.items():
            deadline = time.monotonic() + 155
            while not (directory / "account-compositor.ready").exists():
                if fixture.poll() is not None or time.monotonic() >= deadline:
                    raise RuntimeError(f"Window {view} was not offered")
                time.sleep(0.05)
            if view == first_view:
                receipts[view]["launchToFirstWindowOfferMs"] = (time.monotonic_ns() - launched) / 1_000_000
            command = ["dotnet", str(probe), str(fixture.pid), str(directory), version]

            def capture():
                subprocess.run(command, timeout=90, check=True)
                return json.loads((directory / "account-compositor.json").read_text())

            if view in (SESSION_END, DENSE_SESSION):
                command.append("--hold-session-list" if view == SESSION_END else "--hold-session-detail")
                try:
                    receipts[view].update(settled_session_frame(capture))
                    if not (directory / "account-compositor.ready").is_file() or fixture.poll() is not None:
                        raise RuntimeError("Session fixture released its window during capture")
                    if view == SESSION_END:
                        receipts[view]["rowLayout"] = json.loads((directory / "row-layout.json").read_text())
                finally:
                    (directory / "account-compositor.done").touch()
            else:
                receipts[view].update(capture())
                if view == SESSION_WIDE:
                    receipts[view]["rowLayout"] = json.loads((directory / "row-layout.json").read_text())
            if view == "account":
                receipts[view]["metrics"] = json.loads((directory / "account-metrics.json").read_text())
        if fixture.wait(timeout=60) != 0:
            raise RuntimeError("Fixture cleanup failed")
        if not valid_process_samples(receipts, fixture.pid):
            raise RuntimeError("Incomplete CPU or working-set samples for the WPF fixture process")
    except (RuntimeError, subprocess.SubprocessError, OSError) as exc:
        error = str(exc)
        file = (output / entry).with_suffix(".error.txt")
        if file.is_file():
            error += ": " + file.read_text(encoding="utf-8-sig").splitlines()[0]
        print(f"::error::{version} {entry}: {error}")
    finally:
        if fixture.poll() is None:
            fixture.kill()
            fixture.wait()
    return receipts, error


def changed_pixels(root, size, expected, folder=Path("observed")):
    width, height = size
    paths = [root / version / folder / "owned-frame.bgra" for version in ("release", "candidate")]
    frames = [path.read_bytes() for path in paths]
    if any(len(frame) != width * height * 4 or hashlib.sha256(frame).hexdigest() != digest
           for frame, digest in zip(frames, expected)):
        raise RuntimeError("Inconsistent temporary HWND frame")
    if frames[0] == frames[1]:
        return {"count": 0}
    left, top, right, bottom = width, height, -1, -1
    count = 0
    for i in range(0, len(frames[0]), 4):
        if frames[0][i:i + 4] != frames[1][i:i + 4]:
            y, x = divmod(i // 4, width)
            left, top = min(left, x), min(top, y)
            right, bottom = max(right, x), max(bottom, y)
            count += 1
    return {"count": count, "bounds": [left, top, right + 1, bottom + 1]}


def compare(root, folder, release, current):
    coords = ("X", "Y", "Width", "Height")
    mapped = (release.get("fullClient") is True and current.get("fullClient") is True
              and all(k in release and k in current for k in coords))
    size_equal = (release["Width"], release["Height"]) == (current["Width"], current["Height"]) if mapped else None
    position_equal = (release["X"], release["Y"]) == (current["X"], current["Y"]) if mapped else None
    steady = size_equal is True and position_equal is True
    a, b = (r.get("backing", {}) for r in (release, current))
    def completely_owned(sample):
        return (sample.get("status") == "controlled-frame-compared"
                and sample.get("before", {}).get("Complete") is True
                and sample.get("after", {}).get("Complete") is True
                and all(sample[k].get("Target", 0) > 0 for k in ("before", "after"))
                and bool(sample.get("physicalBgrSha256")))

    compared = steady and all(completely_owned(v) for v in (a, b))
    ai, bi = (r.get("independent", {}) for r in (release, current))
    compositor = bool(size_equal and all(v.get("varied") and v.get("bgraSha256") for v in (ai, bi)))
    receipt = {"release": release, "candidate": current, "sameMappedClient": steady,
               "clientSizeEqual": size_equal, "clientPositionEqual": position_equal,
               "physicalPixelsCompared": compared,
               "physicalPixelsEqual": a["physicalBgrSha256"] == b["physicalBgrSha256"] if compared else None,
               "bothBlendChecksExact": all(v.get("exact") is True for v in (a, b)) if compared else None,
               "compositorPixelsEqual": ai["bgraSha256"] == bi["bgraSha256"] if compositor else None}
    if folder.name in (SESSION_END, DENSE_SESSION):
        receipt["capturesSettled"] = all(r.get("captureSettled") is True for r in (release, current))
    if folder.name in (SESSION_END, SESSION_WIDE):
        receipt["rowLayoutEqual"] = bool(release.get("rowLayout")) and release["rowLayout"] == current.get("rowLayout")
    if compositor:
        receipt["changedCompositorPixels"] = changed_pixels(
            root, (release["Width"], release["Height"]), (ai["bgraSha256"], bi["bgraSha256"]), folder)
    return receipt


def valid_session_rows(layout):
    # Agreement alone would also accept the same missing data on both sides.
    last = "usage.session.session-120"
    if not isinstance(layout, dict) or layout.get("id") != last or layout.get("Focusable") is not True:
        return False
    rows = layout.get("visibleRows")
    if not isinstance(rows, list) or not rows:
        return False
    previous = None
    for row in rows:
        if not isinstance(row, dict) or row.get("IsMouseOver") is not False:
            return False
        key = row.get("id")
        if not isinstance(key, str) or not re.fullmatch(r"usage\.session\.session-[0-9]{1,3}", key):
            return False
        index = int(key.rsplit("-", 1)[1])
        if previous is not None and index != previous + 1:
            return False
        previous = index
        # AnalyticsListsRegression publishes one event per task with costs off.
        # Check visible text as well as the automation name. The chevron and an
        # empty estimate alone must not count as session content.
        title, tokens = f"Task {index:03}", str(index + 1)
        prefix = f"{title}: {tokens} tokens, "
        name, labels = row.get("name"), row.get("labels")
        if not isinstance(name, str) or not name.startswith(prefix):
            return False
        detail = name[len(prefix):]
        suffix = " · 2 whole-session images"
        if (not detail.endswith(suffix) or not detail[:-len(suffix)].strip()
                or not isinstance(labels, list)
                or not all(isinstance(x, str) for x in labels)
                or not all(text in labels for text in (title, tokens, detail))):
            return False
        for field in ("X", "Y", "Width", "Height"):
            value = row.get(field)
            if type(value) not in (int, float) or not math.isfinite(value):
                return False
        if row["Width"] <= 0 or row["Height"] <= 0:
            return False
    return rows[-1]["id"] == last and rows[-1]["name"] == layout.get("name")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--arch", required=True, choices=("x64", "arm64"))
    parser.add_argument("--reference-source", required=True, type=Path)
    parser.add_argument("--library", required=True, type=Path)
    parser.add_argument("--probe", required=True, type=Path)
    parser.add_argument("--output", required=True, type=Path)
    args = parser.parse_args()
    if os.environ.get("GITHUB_ACTIONS") != "true":
        raise SystemExit("This display check runs only on a disposable GitHub runner")
    root = Path(os.environ["RUNNER_TEMP"]) / "coderim-controlled-source"
    root.mkdir()  # A stale fixture is an error.
    # Both builds have private sources and outputs. Use the desktop only after they finish.
    with ThreadPoolExecutor(max_workers=2) as pool:
        builds = [
            pool.submit(prepare, args.reference_source.resolve(), root / "release", None),
            pool.submit(prepare, HERE.parents[2], root / "candidate", args.library.resolve()),
        ]
        for build in builds:
            build.result()
    probe = args.probe.resolve()
    releases, release_error = run("release", root / "release", probe)
    candidates, candidate_error = run("candidate", root / "candidate", probe)
    errors = {"accountRelease": release_error, "accountCandidate": candidate_error}
    account = compare(root, Path("observed"), releases["account"], candidates["account"])
    account["processMeasurementScope"] = (
        "Separate source-built app processes for the synthetic account and view journeys. "
        "For each view, the final capture reports total CPU since process start (100 ns ticks) and current and peak working set (bytes). "
        "Launch to first offer measures until the parent observes the first fixture handshake (50 ms poll), before capture and ownership verification."
    )
    account["scope"] = "stable source and candidate source; original synthetic account navigation"
    account["accountMetricsEqual"] = ("metrics" in releases["account"]
                                      and releases["account"]["metrics"] == candidates["account"].get("metrics"))
    args.output.write_text(json.dumps(account, indent=2) + "\n", encoding="utf-8")
    seed_clock = datetime.now(timezone.utc).isoformat()
    releases, errors["viewsRelease"] = run("release", root / "release", probe, seed_clock)
    candidates, errors["viewsCandidate"] = run("candidate", root / "candidate", probe, seed_clock)
    views = {view: compare(root, Path("views") / view, releases[view], candidates[view]) for view in VIEWS}
    for version in ("release", "candidate"):
        for name in (SESSION_END, DENSE_SESSION, DENSE_TIMELINE, *CONNECTION_VIEWS):
            sample = views[name][version]
            if sample.get("independent", {}).get("bgraSha256"):
                save_owned_png(root / version / "views" / name, sample, args.output.parent / name / (version + ".png"))
        wide = views[SESSION_WIDE][version]
        if wide.get("independent", {}).get("bgraSha256"):
            save_owned_png(root / version / "views" / SESSION_WIDE, wide,
                           args.output.parent / SESSION_END / ("wide-" + version + ".png"))
    routes = {}
    for version in ("release", "candidate"):
        path = root / version / "views/switch-route.json"
        routes[version] = json.loads(path.read_text()) if path.is_file() else None
    lists = {}
    for version in ("release", "candidate"):
        path = root / version / "views/windows-analytics-lists.json"
        lists[version] = json.loads(path.read_text()) if path.is_file() else None
    labels = {}
    for version in ("release", "candidate"):
        path = root / version / "views/windows-analytics-labels.json"
        labels[version] = json.loads(path.read_text()) if path.is_file() else None
    costs = {}
    for version in ("release", "candidate"):
        path = root / version / "views/windows-entity-costs.json"
        costs[version] = json.loads(path.read_text()) if path.is_file() else None
    combined = {**account, "dashboardEntityCosts": costs, "previewSeedClock": seed_clock, "views": views, "fixtureErrors": errors,
                "codexAccountSwitch": routes, "dashboardEntityLists": lists, "dashboardAnalyticsLabels": labels}
    args.output.write_text(json.dumps(combined, indent=2) + "\n", encoding="utf-8")
    different = []
    missing = []
    for name, record in (("account", account), *views.items()):
        print(name, json.dumps({k: v for k, v in record.items() if k not in ("release", "candidate")}))
        if any(record[k] is False for k in ("clientSizeEqual", "clientPositionEqual", "physicalPixelsEqual",
                                            "compositorPixelsEqual", "bothBlendChecksExact")):
            different.append(name)
        if name in (SESSION_END, DENSE_SESSION) and not record["capturesSettled"]:
            different.append(name + " (unstable capture)")
        if name in (SESSION_END, SESSION_WIDE):
            if not record["rowLayoutEqual"]:
                different.append(name + " (session row layout)")
            for version in ("release", "candidate"):
                if not valid_session_rows(record[version].get("rowLayout")):
                    different.append(f"{name} ({version} invalid or hovered session rows)")
        if any(record[k].get("fullClient") is False for k in ("release", "candidate")):
            different.append(name + " (client clipped)")
        if record["compositorPixelsEqual"] is None:
            missing.append(name + " (WGC)")
        if record["physicalPixelsEqual"] is None:
            if args.arch == "x64":
                missing.append(name + " (desktop)")
            else:
                print(f"::warning::{name}: ARM64 desktop comparison is unverified. See the ownership receipts.")
    samples = {"projects-first": 1, "sessions-first": 1, "projects-refresh": 7, "sessions-search-all": 7, "sessions-search-one": 7}
    for version, timings in costs.items():
        if (not timings or set(timings) != set(samples)
                or any(len(timings[key]) != n or any(s["elapsed"] <= 0 or s["bytes"] <= 0 for s in timings[key])
                       for key, n in samples.items())):
            raise SystemExit(f"The {version} dashboard entity timings did not finish")
    if (not lists["release"] or not lists["release"].get("completed")
            or len(lists["release"].get("checks", [])) != 7 or lists["candidate"] != lists["release"]):
        raise SystemExit("The Projects/Sessions search, focus, period or detail route checks differed or did not finish")
    if (not labels["release"] or not labels["release"].get("completed")
            or len(labels["release"].get("checks", [])) != 5 or labels["candidate"] != labels["release"]):
        raise SystemExit("The titles, project totals, missing-title fallback or source-integrity checks differed or did not finish")
    if not account["accountMetricsEqual"]:
        raise SystemExit("Synthetic account totals or their displayed text differ or are missing")
    if any(errors.values()):
        raise SystemExit("One or more synthetic fixture sequences failed; see the per-view results")
    for version, route in routes.items():
        expected_route = {"action": "Switch", "keyboardAccessible": True, "opened": "Codex Accounts",
                          "emptyVault": True, "addAccount": True, "showsSaveCurrent": version == "release",
                          "officialLogin": version == "candidate"}
        if route != expected_route:
            raise SystemExit(f"The {version} account route or empty-vault actions did not match")
    if different or missing:
        if different:
            print("::error::Window geometry, pixels or composition differed on " + ", ".join(different))
        if missing:
            print("::error::Required native display evidence missing on " + ", ".join(missing))
        raise SystemExit(1)


if __name__ == "__main__":
    main()

"""Local contract tests for release verification. No GUI, credentials or device."""
from contextlib import redirect_stderr, redirect_stdout
import base64
import hashlib
import importlib.util
import io
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
import zlib
from types import SimpleNamespace
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[2]
KIT = ROOT / "Scripts/rust_migration/release_checks"
SPEC = importlib.util.spec_from_file_location("release_checks", KIT / "run.py")
tool = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(tool)
MAC_SPEC = importlib.util.spec_from_file_location("macos_checks", KIT / "macos.py")
mac = importlib.util.module_from_spec(MAC_SPEC)
MAC_SPEC.loader.exec_module(mac)
WIN_SPEC = importlib.util.spec_from_file_location("windows_checks", KIT / "windows.py")
win = importlib.util.module_from_spec(WIN_SPEC)
WIN_SPEC.loader.exec_module(win)


class WindowsEvidence(unittest.TestCase):
    def test_public_zip_checks_every_staged_file_before_launch(self):
        files = {"CodeRim.exe": "1" * 64, "CodeRimCLI.exe": "2" * 64, win.WORKER: "3" * 64}
        canonical = hashlib.sha256(json.dumps(files, separators=(",", ":"), sort_keys=True).encode()).hexdigest()
        for arch in ("X64", "Arm64"):
            with self.subTest(arch=arch), patch.dict(win.PUBLIC_INVENTORIES, {arch: canonical}):
                self.assertTrue(win._reference_inventory(dict(reversed(list(files.items()))), arch))
                for name in files:
                    missing = files.copy()
                    del missing[name]
                    self.assertFalse(win._reference_inventory(missing, arch))
                    self.assertFalse(win._reference_inventory({**files, name: "f" * 64}, arch))
                self.assertFalse(win._reference_inventory({**files, "extra.dll": "4" * 64}, arch))

    def test_wrong_release_inventory_blocks_both_smokes(self):
        host = SimpleNamespace(platform="win32", getwindowsversion=lambda: SimpleNamespace(build=22621))
        args = SimpleNamespace(isolated_desktop=True, platform="windows-x64", reference="ref", candidate="next")
        with (patch.object(win, "sys", host), patch.object(win, "_clean_desktop", return_value=True),
              patch.object(win, "_package", side_effect=[{"CodeRim.exe": "a"}, {"CodeRim.exe": "b"}]),
              patch.object(win, "_file_version", return_value=(2, 1, 41, 0)),
              patch.object(win, "_smoke") as smoke):
            result = win.run(args, None, None)
            self.assertEqual((result["checks"][-1]["name"], result["checks"][-1]["status"]),
                             ("reference inventory", "BLOCKED"))
            smoke.assert_not_called()

    def test_complete_client_at_negative_origin_and_fractional_dpi(self):
        client = dict(X=-1100, Y=30, Width=980, Height=720)
        virtual = dict(X=-1920, Y=0, Width=3840, Height=1080)
        success = dict(OwnedBefore=9, OwnedAfter=9, Status="verified", HasDrawing=True, DifferentPixels=0)
        receipt = dict(captureStatus="verified", screenPixelsVerified=True, samplePoints=9, ownedSamplePoints=9,
                       attempts=[{"Status": "hwnd-render-unavailable"}, success], virtualScreen=virtual,
                       requested=dict(client, Width=981), fullWindowCaptured=False, nativeClient=client, captured=client)
        self.assertEqual(win._verified_client(receipt), (980, 720))
        for change in (dict(nativeClient=dict(client, X=-1932), captured=dict(client, X=-1920, Width=968)),
                       dict(nativeClient=dict(client, X=-1932), captured=dict(client, X=-1932)),
                       dict(captured=dict(client, X=-1099)), dict(captured=None), dict(ownedSamplePoints=8),
                       dict(attempts=[]), dict(attempts=[dict(success, OwnedAfter=8)]),
                       dict(attempts=[dict(success, DifferentPixels=False)]),
                       dict(attempts=[dict(success, DifferentPixels=1)]), dict(screenPixelsVerified=False)):
            with self.subTest(change=change):
                self.assertIsNone(win._verified_client({**receipt, **change}))

    @staticmethod
    def png_chunk(kind, data):
        return (len(data).to_bytes(4, "big") + kind + data
                + zlib.crc32(kind + data).to_bytes(4, "big"))

    def test_window_renders_never_substitute_for_verified_desktop_pixels(self):
        chunk = self.png_chunk
        header = b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", b"\0\0\0\1\0\0\0\1\x08\x02\0\0\0")
        image = header + chunk(b"IDAT", zlib.compress(b"\0\x10\x20\x30")) + chunk(b"IEND", b"")
        name = "windows-notch-shell-Top.screen.hwnd.png"
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            src = root / "src"
            src.mkdir()
            for key in win.DESKTOP:
                (src / f"windows-{key}.png").write_bytes(image)
                (src / f"windows-{key}.screen.png").write_bytes(b"unverified screen")
            (src / name).write_bytes(image)
            receipt = dict(captureStatus="fixture-ownership-incomplete", screenPixelsVerified=False,
                           attempts=[dict(HasDrawing=True), dict(HasDrawing=False)])
            self.assertIsNone(win._verified_client(receipt))
            for candidate in (False, True):
                dest = root / str(candidate)
                dest.mkdir()
                if candidate:
                    for key in win.DESKTOP:
                        draw = receipt if key == "notch-shell-Top" else {"attempts": [dict(HasDrawing=False)]}
                        (dest / f"windows-{key}.screen.png.capture.json").write_text(json.dumps(draw))
                renders = win._window_renders(src, dest, candidate)
                self.assertEqual(len(renders), 10)
                self.assertEqual(set(renders.values()), {hashlib.sha256(image).hexdigest()})
                self.assertEqual(len(list(dest.glob("*.png"))), 10 + int(candidate))
                self.assertFalse(list(dest.glob("*.screen.png")))
                self.assertEqual((dest / name).exists(), candidate)
            (src / name).write_bytes(image[:-1])
            with self.assertRaises(ValueError):
                win._window_renders(src, dest, True)
            (src / name).unlink()
            with self.assertRaises(FileNotFoundError):
                win._window_renders(src, dest, True)
            (src / "windows-notch-shell-Top.png").write_bytes(image[:-1])
            with self.assertRaises(ValueError):
                win._window_renders(src, dest, False)

    def test_only_complete_single_frame_smoke_images(self):
        chunk = self.png_chunk

        def png(width, height, compressed, *, header=b"\x08\x02\0\0\0", before=b"", after=b""):
            shape = width.to_bytes(4, "big") + height.to_bytes(4, "big")
            return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", shape + header) + before
                    + chunk(b"IDAT", compressed) + after + chunk(b"IEND", b""))

        row = b"\x02\x44\x74\x1f"
        stream = zlib.compress(row)
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "dashboard.png"
            path.write_bytes(png(1, 1, stream[:2], after=chunk(b"IDAT", stream[2:])))
            self.assertEqual(win._png(path), hashlib.sha256(path.read_bytes()).hexdigest())
            srgb = chunk(b"sRGB", b"\0")
            gamma = chunk(b"gAMA", (45455).to_bytes(4, "big"))
            linear = chunk(b"gAMA", (100000).to_bytes(4, "big"))
            for prefix in (gamma + srgb, srgb + gamma, linear):
                path.write_bytes(png(1, 1, stream, before=prefix))
                self.assertEqual(win._png(path), hashlib.sha256(path.read_bytes()).hexdigest())
            for name, damaged in {
                "sRGB then incompatible gamma": png(1, 1, stream, before=srgb + linear),
                "incompatible gamma then sRGB": png(1, 1, stream, before=linear + srgb),
                "gamma overflow": png(1, 1, stream, before=chunk(b"gAMA", b"\x80" + bytes(3))),
                "density x overflow": png(1, 1, stream, before=chunk(b"pHYs", b"\x80" + bytes(8))),
                "density y overflow": png(1, 1, stream, before=chunk(b"pHYs", bytes(4) + b"\x80" + bytes(4))),
                "arbitrary payload": png(1, 1, b"no pixels"),
                "bad zlib checksum": png(1, 1, stream[:-1] + bytes([stream[-1] ^ 1])),
                "truncated": png(1, 1, stream[:-2]),
                "missing row": png(1, 2, stream),
                "invalid filter": png(1, 2, zlib.compress(row + b"\x05abc")),
                "too many pixels": png(1, 1, zlib.compress(row * 20000)),
                "second stream": png(1, 1, stream + stream),
                "extra stream": png(1, 1, stream, after=chunk(b"IDAT", stream)),
                "separated": png(1, 1, stream[:3], after=chunk(b"tEXt", b"a\0b") + chunk(b"IDAT", stream[3:])),
                "broken transparency": png(1, 1, stream, before=chunk(b"tRNS", b"\0")),
                "bad intent": png(1, 1, stream, before=chunk(b"sRGB", b"\4")),
                "duplicate intent": png(1, 1, stream, before=chunk(b"sRGB", b"\0") * 2),
                "late color": png(1, 1, stream, after=chunk(b"gAMA", b"\0\0\1\0")),
                "zero gamma": png(1, 1, stream, before=chunk(b"gAMA", bytes(4))),
                "bad units": png(1, 1, stream, before=chunk(b"pHYs", bytes(8) + b"\2")),
                "unknown critical": png(1, 1, stream, before=chunk(b"ABCD", b"")),
                "animation": png(1, 1, stream, before=chunk(b"acTL", bytes.fromhex("0000000200000000"))),
                "frame after image": png(1, 1, stream, after=chunk(b"fdAT", stream)),
                "impossible dimensions": png(2**31, 2**31, stream),
                "bad color": png(1, 1, stream, header=b"\x08\x05\0\0\0"),
            }.items():
                with self.subTest(case=name), self.assertRaises(ValueError):
                    path.write_bytes(damaged)
                    win._png(path)

    def test_smoke_images_can_span_decoder_blocks_and_many_data_chunks(self):
        chunk = self.png_chunk
        width = 8192
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "large.png"
            for channels, kind in ((2, 4), (3, 2), (4, 6)):
                raw = b"".join(bytes([i % 5]) + bytes(range(256)) * (channels * width // 256)
                               for i in range(19))
                stream = zlib.compress(raw, level=0)
                header = width.to_bytes(4, "big") + (19).to_bytes(4, "big") + bytes([8, kind, 0, 0, 0])
                data = b"".join(chunk(b"IDAT", stream[i:i+85321]) for i in range(0, len(stream), 85321))
                path.write_bytes(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header) + data + chunk(b"IEND", b""))
                self.assertEqual(win._png(path, (width, 19)), hashlib.sha256(path.read_bytes()).hexdigest())

    def test_client_image_size_must_match(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "client.png"
            path.write_bytes(base64.b64decode(
                "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+ip1sAAAAASUVORK5CYII="))
            self.assertEqual(win._png(path, (1, 1)), hashlib.sha256(path.read_bytes()).hexdigest())
            with self.assertRaises(ValueError):
                win._png(path, (2, 1))
            valid = path.read_bytes()
            for damaged in (valid[:-1], valid + b"!", valid[:33] + valid[-12:],
                            valid[:43] + bytes([valid[43] ^ 1]) + valid[44:],
                            valid[:-16] + bytes.fromhex("ef9a033f") + valid[-12:]):
                path.write_bytes(damaged)
                with self.assertRaises(ValueError):
                    win._png(path, (1, 1))


class LaunchDiagnostics(unittest.TestCase):
    def setUp(self):
        self.addCleanup(setattr, sys, "path", sys.path[:])
        sys.path.insert(0, str(KIT.parent))
        spec = importlib.util.spec_from_file_location("gui_idle", KIT.parent / "benchmark_gui_idle.py")
        self.bench = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(self.bench)
        self.app = Path("/private/isolated/CodeRim")
        self.pid = 923772
        self.observe = {"notch_probe": {"last_absent_ms": {"start": 150, "end": 154}},
                        "visible_window_ms": 175}

    def event(self, ms, stage, thread=845385, **change):
        category, text = {
            "start": ("lifecycle", "willFinishLaunching"),
            "status": ("statusitem", "status item installed (image: true)"),
            "did": ("lifecycle", "didFinishLaunching"),
            "panel": ("notch", "panel private-rect on screen private-display"),
        }[stage]
        item = dict(processID=self.pid, processImagePath=str(self.app), threadID=thread,
                    category=category, eventMessage=text, subsystem="dev.coderim.CodeRim",
                    timestamp=f"2026-12-20T12:00:00.{ms:06d}+0000")
        return json.dumps({**item, **change}).encode()

    def read(self, *events):
        clock = self.bench.datetime.datetime.fromisoformat("2026-12-20T12:00:00.010+00:00").timestamp()
        process = dict(pid=self.pid, start=100, end=100.250)
        return self.bench.launch_stages(iter(events), self.app, process, clock - 100, self.observe)

    def test_post_panel_events_in_timestamp_order_without_identity_or_log_text(self):
        stages, info = self.read(self.event(180000, "panel"), self.event(55000, "status"),
                                 self.event(90000, "panel"), self.event(105000, "did"),
                                 self.event(200000, "panel"), self.event(115000, "panel"),
                                 self.event(80000, "panel"), self.event(30000, "start"))
        self.assertEqual(set(stages), {"will_finish_ms", "status_item_ms", "panel_ms"})
        for field, expected in (("will_finish_ms", 20), ("status_item_ms", 45), ("panel_ms", 70)):
            self.assertAlmostEqual(stages[field], expected, places=3)
        self.assertEqual(info["did_finish"]["position"], "before_absent_request")
        for field in ("status_item", "did_finish", "first_panel"):
            self.assertEqual(info[field]["thread"], "same")
        self.assertEqual(info["later_panels"], dict(before_absent_request=2, observation_interval=1,
                                                    after_visible_response=1, unknown=0))
        self.assertAlmostEqual(info["last_same_thread_panel_before_absent_ms"], 105, places=3)
        for sensitive in ("private", "2026-", "923772", "845385", "CodeRim", "lifecycle"):
            self.assertNotIn(sensitive, json.dumps(info))

    def test_ambiguous_json_and_noninteger_process_are_not_launch_events(self):
        start = self.event(15000, "start")
        panel = self.event(40000, "panel")
        invalid = [panel.replace(b'"threadID":', b'"threadID": 99, "threadID":'),
                   panel.replace(b'"timestamp":', b'"timestamp": null, "timestamp":'),
                   self.event(50000, "panel", processID=float(self.pid))]
        stages, info = self.read(start, *invalid)
        self.assertIsNone(stages["panel_ms"])
        self.assertEqual(info["first_panel"]["count"], 0)
        self.assertEqual(sum(info["later_panels"].values()), 0)

    def test_wrong_process_unrelated_lines_and_ambiguous_events(self):
        start = self.event(20000, "start")
        ignored = [b"not an event", b"{", self.event(500, "start"), self.event(270000, "start"),
                   self.event(30000, "start", processID=1), self.event(35000, "start", subsystem="other"),
                   self.event(40000, "start", processImagePath="/other"),
                   self.event(45000, "start", timestamp="2026-12-20T12:00:00.045")]
        for events in (ignored, [start, start]):
            self.assertIn("unavailable", self.read(*events)[1])
        stages, info = self.read(*ignored, start, self.event(19000, "status"), self.event(50000, "did"),
                                 self.event(51000, "did"), self.event(80000, "panel"),
                                 self.event(80000, "panel", 11), self.event(82000, "panel"))
        self.assertAlmostEqual(stages["will_finish_ms"], 10, places=3)
        self.assertEqual(info["later_panels"]["unknown"], 2)
        for field in ("first_panel", "did_finish", "status_item"):
            self.assertEqual(info[field]["thread"], "unknown")

    def test_boundaries_and_invalid_threads_never_certify_progress(self):
        start, panel = self.event(20000, "start"), self.event(30000, "panel")
        _, info = self.read(start, panel, self.event(35000, "did", 7),
                            *(self.event(t, "panel") for t in (159000, 160000, 161000, 184000, 185000, 186000)),
                            *(self.event(100000+i, "panel", tid) for i, tid in
                              enumerate((None, False, True, 0, -1, 845385.0, "845385", 222, 2**64))))
        self.assertEqual(info["later_panels"]["unknown"], 15)
        self.assertIsNone(info["last_same_thread_panel_before_absent_ms"])
        self.assertEqual(info["did_finish"]["thread"], "different")
        self.observe["notch_probe"]["last_absent_ms"] = None
        _, info = self.read(start, panel, self.event(90000, "panel"))
        self.assertEqual(info["did_finish"]["count"], 0)
        self.assertEqual(info["later_panels"]["unknown"], 1)
        self.assertIsNone(info["last_same_thread_panel_before_absent_ms"])


class MacSamples(unittest.TestCase):
    hashes = {"reference": "a" * 64, "candidate": "b" * 64}

    @staticmethod
    def popup():
        def capture(window):
            bounds = {"X": -293.5, "Y": -1, "Width": 231, "Height": 152}
            return dict(popupWindow=window, popupBounds=bounds,
                        popupAfterCapture=dict(window=window, bounds=bounds.copy()))
        return dict(reference=capture(12), candidate=capture(31),
                    visual=dict(size=[462, 304], differentPixels=0))

    def test_packaged_menu_compares_position_even_for_identical_rasters(self):
        mac.validate_popup(self.popup())
        for key in ("X", "Y", "Width", "Height"):
            doc = self.popup()
            doc["candidate"]["popupBounds"][key] += 38
            doc["candidate"]["popupAfterCapture"]["bounds"][key] += 38
            with self.subTest(key=key), self.assertRaises(ValueError):
                mac.validate_popup(doc)

    def test_packaged_menu_rejects_movement_or_replacement(self):
        for side in mac.SIDES:
            for mutation in ("missing", "window", "movement", "missingBounds"):
                doc = self.popup()
                item = doc[side]
                if mutation == "missing":
                    del item["popupAfterCapture"]
                elif mutation == "window":
                    item["popupAfterCapture"]["window"] += 1
                elif mutation == "movement":
                    item["popupAfterCapture"]["bounds"]["X"] += 0.5
                else:
                    del item["popupBounds"]
                with self.subTest(side=side, mutation=mutation), self.assertRaises(ValueError):
                    mac.validate_popup(doc)

    def test_packaged_menu_rejects_matching_invalid_metadata_and_pixel_differences(self):
        for key, value in [("X", True), ("Y", float("nan")), ("Width", 0), ("Width", float("inf")),
                           ("Height", -1), ("Height", "152"), ("X", 10 ** 500)]:
            doc = self.popup()
            for side in mac.SIDES:
                doc[side]["popupBounds"][key] = doc[side]["popupAfterCapture"]["bounds"][key] = value
            with self.subTest(key=key, value=value), self.assertRaises(ValueError):
                mac.validate_popup(doc)
        for change in (dict(differentPixels=4), dict(differentPixels=False), dict(size=[0, 304]),
                       dict(size=[462]), dict(size=[True, 304])):
            doc = self.popup()
            doc["visual"].update(change)
            with self.subTest(change=change), self.assertRaises(ValueError):
                mac.validate_popup(doc)

    @staticmethod
    def observer(cpu, energy=0):
        return dict(session_locked=0, visible_notches=1, cpu_ms=cpu, user_cpu_ms=cpu - 2,
                    system_cpu_ms=2, runnable_ms=cpu * 2, resident_bytes=8192, footprint_bytes=2048,
                    peak_footprint_bytes=4096, interrupt_wakeups=5, package_idle_wakeups=2,
                    disk_read_bytes=1024, disk_written_bytes=512, logical_writes=5, energy_nj=energy, pageins=1)

    @staticmethod
    def pairs(count):
        for pair in range(1, count + 1):
            for side in (("reference", "candidate") if pair % 2 else ("candidate", "reference")):
                yield pair, side

    def idle(self):
        rows = []
        for pair, side in self.pairs(3):
            change = 90 * pair
            delta = dict(cpu_ms=change, energy_nj=pair, disk_read_bytes=0, disk_written_bytes=0,
                         interrupt_wakeups=0, package_idle_wakeups=0, logical_writes=0)
            rows.append(dict(pair=pair, app=side, seconds=90, start=self.observer(100),
                             end=self.observer(100 + change, pair), delta=delta, cpu_percent=pair / 10))
        median = dict(rows[2]["delta"], cpu_percent=0.2, resident_bytes=8192, footprint_bytes=2048,
                      peak_footprint_bytes=4096)
        return dict(sha256=self.hashes, samples=rows, warmup_s=45, interval_s=90,
                    median={"reference": median.copy(), "candidate": median.copy()})

    def launches(self):
        def phase(ms):
            counters = dict(user_cpu_ms=1, system_cpu_ms=0, runnable_ms=1, pageins=0, disk_read_bytes=0)
            probe = dict(count=2, first=dict(start_ms=1, end_ms=2, visible_notches=0, cpu_ms=1),
                         first_counters=counters, last_absent_counters=counters.copy(),
                         last_absent_ms=dict(start=1, end=2), last_absent_cpu_ms=1,
                         first_visible_start_ms=ms - 1,
                         longest_gap_ms=ms - 3, longest_probe_ms=1, total_probe_ms=2)
            return dict(visible_window_ms=ms, sample=self.observer(10), notch_probe=probe)

        rows = []
        for pair, side in self.pairs(6):
            ms = 100 + pair + (5 if side == "candidate" else 0)
            rows.append(dict(pair=pair, app=side, fresh_profile=phase(ms), reopened_profile=phase(ms - 10)))
        return dict(sha256=self.hashes, launch_first="reference", samples=rows,
                    median={"reference": dict(fresh_profile=103.5, reopened_profile=93.5),
                            "candidate": dict(fresh_profile=108.5, reopened_profile=98.5)})

    def test_launch_checks_both_profiles_and_visibility(self):
        doc = self.launches()
        result = mac._launch_metrics(doc, self.hashes)
        self.assertEqual(result["fresh_profile"]["pairedDeltaMs"], [5] * 6)
        self.assertEqual(result["reopened_profile"]["medianDeltaMs"], 5)
        for key, bad in (("session_locked", 1), ("session_locked", -1), ("visible_notches", 0),
                         ("visible_notches", 2), ("visible_notches", True), ("cpu_ms", float("nan"))):
            doc = self.launches()
            doc["samples"][-1]["reopened_profile"]["sample"][key] = bad
            with self.subTest(key=key, bad=bad), self.assertRaises(ValueError):
                mac._launch_metrics(doc, self.hashes)
        doc = self.launches()
        doc["median"]["candidate"]["fresh_profile"] += 1
        with self.assertRaises(ValueError):
            mac._launch_metrics(doc, self.hashes)
        doc = self.launches()
        doc["samples"][0]["fresh_profile"]["notch_probe"]["last_absent_ms"]["end"] = 120
        with self.assertRaises(ValueError):
            mac._launch_metrics(doc, self.hashes)

    def test_first_probe_may_already_see_the_window(self):
        doc = self.launches()
        phase = doc["samples"][0]["fresh_profile"]
        elapsed = phase["visible_window_ms"]
        phase["notch_probe"] = dict(count=1, first=dict(start_ms=1, end_ms=elapsed, visible_notches=1, cpu_ms=10),
                                    first_counters=dict(user_cpu_ms=8, system_cpu_ms=2, runnable_ms=20,
                                                        pageins=1, disk_read_bytes=1024),
                                    last_absent_counters=None, last_absent_ms=None, last_absent_cpu_ms=None,
                                    first_visible_start_ms=1,
                                    longest_gap_ms=None, longest_probe_ms=elapsed - 1, total_probe_ms=elapsed - 1)
        self.assertEqual(mac._launch_metrics(doc, self.hashes)["fresh_profile"]["medianDeltaMs"], 5)
        phase["visible_window_ms"] += 1
        with self.assertRaises(ValueError):
            mac._launch_metrics(doc, self.hashes)

    def test_launch_probe_intervals_and_counter_history(self):
        for key, value in (("count", 1000000), ("longest_gap_ms", 11), ("total_probe_ms", 3),
                           ("first_counters", None), ("last_absent_counters", None),
                           ("first_visible_start_ms", 101), ("last_absent_cpu_ms", 1.5)):
            doc = self.launches()
            doc["samples"][0]["fresh_profile"]["notch_probe"][key] = value
            with self.subTest(key=key), self.assertRaises((ValueError, TypeError)):
                mac._launch_metrics(doc, self.hashes)
        doc = self.launches()
        phase = doc["samples"][10]["reopened_profile"]
        phase["visible_window_ms"] = phase["notch_probe"]["first_visible_start_ms"]
        with self.assertRaises(ValueError):
            mac._launch_metrics(doc, self.hashes)

    def test_longest_probe_must_fit_an_interval(self):
        phase = self.launches()["samples"][0]["fresh_profile"]
        probe = phase["notch_probe"]
        probe.update(count=3, last_absent_ms=dict(start=51, end=52),
                     longest_gap_ms=49, total_probe_ms=3)
        self.assertEqual(mac._launch_time(phase), 101)
        probe["longest_probe_ms"] = 2
        with self.assertRaises(ValueError):
            mac._launch_time(phase)

    def test_launch_order_must_match_the_requested_schedule(self):
        doc = self.launches()
        doc["launch_first"] = "candidate"
        rows = doc["samples"]
        for index in range(0, len(rows), 2):
            rows[index:index + 2] = reversed(rows[index:index + 2])
        with self.assertRaises(ValueError):
            mac._launch_metrics(doc, self.hashes)
        result = mac._launch_metrics(doc, self.hashes, expected_first="candidate")
        self.assertEqual(result["fresh_profile"]["pairedDeltaMs"], [5] * 6)

    def test_idle_requires_raw_samples_and_recomputes_every_interval(self):
        doc = self.idle()
        self.assertEqual(mac._idle_metrics(doc, self.hashes), doc["median"])
        doc["samples"] = [dict(pair=r["pair"], app=r["app"]) for r in doc["samples"]]
        with self.assertRaises((KeyError, ValueError)):
            mac._idle_metrics(doc, self.hashes)
        for group, key, bad in (("", "seconds", 89), ("", "seconds", float("inf")), ("", "cpu_percent", 0.5),
                               ("start", "session_locked", 1), ("end", "visible_notches", 0),
                               ("end", "resident_bytes", 0), ("end", "disk_read_bytes", 512),
                               ("start", "peak_footprint_bytes", 1),
                               ("delta", "cpu_ms", 30), ("delta", "logical_writes", False)):
            doc = self.idle()
            row = doc["samples"][0]
            (row[group] if group else row)[key] = bad
            with self.subTest(group=group, key=key), self.assertRaises(ValueError):
                mac._idle_metrics(doc, self.hashes)
        for key in self.idle()["median"]["candidate"]:
            doc = self.idle()
            doc["median"]["candidate"][key] += 1
            with self.subTest(key=key), self.assertRaises(ValueError):
                mac._idle_metrics(doc, self.hashes)

    def test_zero_energy_change_is_unverified_even_with_nonzero_medians(self):
        doc = self.idle()
        self.assertEqual(mac._energy_status(doc["samples"])[0], "PASS")
        first = doc["samples"][0]
        first["delta"]["energy_nj"] = first["end"]["energy_nj"] = 0
        self.assertEqual(mac._idle_metrics(doc, self.hashes)["reference"]["energy_nj"], 2)
        self.assertEqual(mac._energy_status(doc["samples"])[0], "UNVERIFIED")


class MacFocusedChecks(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.addCleanup(setattr, sys, "path", sys.path[:])
        self.home = Path(temp.name).resolve()
        self.hashes = dict(reference="1" * 64, candidate="2" * 64)

    def test_plans_and_incompatible_arguments_do_not_launch(self):
        platform = ["--platform", "macos-x86_64"]
        with patch.object(tool.importlib, "import_module", return_value=mac), patch.object(mac, "run") as run:
            for kind, option, expected in [("settings", "--settings-first", "candidate/Dark"),
                                           ("recovery", "--recovery-first", "Required --package-bridge")]:
                stream = io.StringIO()
                with redirect_stdout(stream):
                    self.assertEqual(tool.main([*platform, "--mac-only", kind, option, "candidate", "--plan"]), 0)
                self.assertIn(expected, stream.getvalue())
                self.assertIn("UNVERIFIED", stream.getvalue())
                self.assertNotIn("launch pairs", stream.getvalue())
            bad = [["--platform", "iphone", "--mac-only", "settings", "--plan"],
                   ["--platform", "windows-x64", "--settings-first", "candidate", "--plan"],
                   [*platform, "--mac-only", "settings", "--package-bridge", "archive", "pin", "--plan"],
                   [*platform, "--mac-only", "settings", "--recovery-first", "candidate", "--plan"],
                   [*platform, "--mac-only", "recovery", "--settings-first", "reference", "--plan"],
                   [*platform, "--mac-only", "recovery"]]
            for argv in bad:
                with self.subTest(argv=argv), redirect_stderr(io.StringIO()) as log, self.assertRaises(SystemExit):
                    tool.main(argv)
                self.assertIn("error:", log.getvalue())
            with patch.dict(tool.os.environ, {"GITHUB_ACTIONS": "true"}), redirect_stderr(io.StringIO()) as log:
                with self.assertRaises(SystemExit):
                    tool.main([*platform, "--settings-first", "reference"])
                self.assertIn("Cannot override CI", log.getvalue())
            run.assert_not_called()

    def test_settings_capture_orders_and_no_hosted_override(self):
        spec = importlib.util.spec_from_file_location("settings_check", KIT.parent / "settings-window/check.py")
        check = importlib.util.module_from_spec(spec)
        # Exercise the order and argument handling without loading any platform helpers.
        deps = {"populated": SimpleNamespace(), "benchmark_gui_idle": SimpleNamespace(isolated_process=None, observer_session=None),
                "check_macos_data_rollback": SimpleNamespace(PROFILE=None, STABLE_EXECUTABLE_SHA256=None, add_tokens=None, query=None)}
        with patch.dict(sys.modules, deps):
            spec.loader.exec_module(check)
        self.assertEqual(check.capture_order(None), [("reference", "Dark"), ("reference", "Light"),
                                                   ("candidate", "Dark"), ("candidate", "Light")])
        for number, first, second in [(10, "reference", "candidate"), (11, "candidate", "reference")]:
            order = [(first, "Dark"), (second, "Dark"), (second, "Light"), (first, "Light")]
            self.assertEqual(check.capture_order(str(number)), order)
            self.assertEqual(check.capture_order(None, first), order)
            self.assertEqual(mac._settings_order(first), [f"{role}/{mode}" for role, mode in order])
            with self.assertRaises(ValueError):
                check.capture_order(str(number), first)
        with patch.dict(tool.os.environ, {"CI": "true"}), redirect_stderr(io.StringIO()) as log, \
                patch.object(sys, "argv", ["check.py", "a", "b", str(self.home / "out"), "--settings-first", "candidate"]):
            with self.assertRaises(SystemExit):
                check.main()
            self.assertIn("Cannot override CI", log.getvalue())
            self.assertFalse((self.home / "out").exists())

    def focused(self, only, *, first=None, issue=None):
        out = Path(tempfile.mkdtemp(dir=self.home))
        bridge = out / "fixture.a"
        bridge.write_bytes(b"fixture")
        pin = mac._digest(bridge)
        args = SimpleNamespace(platform="macos-x86_64", mac_only=only, settings_first=first,
                               package_bridge=[str(bridge), pin] if only == "recovery" else None,
                               recovery_first="candidate")
        calls = []
        expected = mac._settings_order(first)

        def command(argv, env, work, timeout, log=None):
            if "--find" in argv or "--exists" in argv:
                return 0
            if "-c" in argv:
                self.assertEqual((only, timeout, argv[-1]), ("recovery", 420, "candidate"))
                calls.append("recovery")
                buttons = [["Restart CodeRim to finish updating", "Restart Now", "Later"]]
                order = ["candidate", "published"]
                doc = dict(complete=True, errors={}, timedOut=[], arch="x86_64", bridgeSha256=pin,
                           recoveryOrder=order[::-1] if issue == "reversed" else order,
                           observerSHA256={} if issue == "observer" else {"probe": "d" * 64},
                           recoveryIconInputSHA256=dict(published="a", candidate="b"),
                           sourceProbes=dict(published=buttons, candidate=buttons))
                (out / "recovery.json").write_text(json.dumps(doc))
                return 0
            calls.append(log.stem)
            populated = log.stem.startswith("populated")
            folder = out / ("populated" if populated else "settings")
            if argv[4].name == "check.py":
                self.assertEqual("--populated-usage" in argv, populated)
                self.assertEqual(argv[7], folder)
                if first:
                    self.assertEqual(argv[-2:], ["--settings-first", first])
                else:
                    self.assertNotIn("--settings-first", argv)
                folder.mkdir()
                order = expected[::-1] if not populated and issue == "capture order" else expected
                (folder / "capture.json").write_text(json.dumps(dict(sessionOrder=order)))
                return int(not populated and issue == "capture exit")
            self.assertEqual(argv[4].name, "compare.py")
            count = 4 if populated else 24
            doc = dict(sha256=self.hashes, pairs=[{}] * count, wrongAppearance=[], captureFailures={}, sessionOrder=expected)
            if populated:
                if issue == "comparison order":
                    doc["sessionOrder"] = expected[::-1]
                if issue == "missing":
                    doc["pairs"].pop()
                if issue == "identity":
                    doc["sha256"] = {}
            (folder / "comparison.json").write_text(json.dumps(doc))
            return int(not populated and issue == "compare exit")

        with patch.object(mac, "_environment", return_value={}), patch.object(mac, "_desktop_available", return_value=True), \
                patch.object(mac, "_apps", return_value=([self.home / "left", self.home / "right"], self.hashes)), \
                patch.object(mac, "_tool_inputs", return_value={"probe": "d" * 64}), \
                patch.object(mac, "_command", side_effect=command), patch.object(Path, "is_file", return_value=True), \
                patch.object(mac.shutil, "which", return_value="pkg-config"), redirect_stdout(io.StringIO()), \
                patch.object(mac, "_permissions", return_value=issue != "permissions") as permissions:
            results = mac._execute(args, self.home, out, self.home)
        self.assertEqual(permissions.call_count, int(only == "settings"))
        self.assertEqual(results["executableSHA256"], self.hashes)
        self.assertEqual(results["macOnly"], only)
        rows = results["checks"]
        selected = mac.CHECKS[3:5] if only == "settings" else mac.CHECKS[6:]
        self.assertEqual(sorted(row["name"] for row in rows if row["name"] in mac.CHECKS), sorted(mac.CHECKS))
        self.assertTrue(all(row["status"] == "UNVERIFIED" for row in rows
                            if row["name"] in mac.CHECKS and row["name"] not in selected))
        return calls, [row["status"] for row in rows if row["name"] in selected], tool.status(rows)

    def test_separate_older_observers_cannot_claim_new_results(self):
        root = self.home / "Scripts/rust_migration"
        for group in (mac._RECOVERY_TOOLS, mac._SETTINGS_TOOLS):
            for name in group:
                file = root / name
                file.parent.mkdir(parents=True, exist_ok=True)
                file.write_bytes((KIT.parent / name).read_bytes())
            expected = {name: tool.digest(root / name) for name in group}
            self.assertEqual(mac._tool_inputs(root, group), expected)
            for name in group:
                with self.subTest(name=name):
                    file = root / name
                    original = file.read_bytes()
                    file.write_bytes(b"older observer")
                    with self.assertRaises(ValueError):
                        mac._tool_inputs(root, group)
                    file.unlink()
                    with self.assertRaises(FileNotFoundError):
                        mac._tool_inputs(root, group)
                    file.write_bytes(original)

    def test_settings_never_hides_a_failure_or_skips_the_second_suite(self):
        sequence = ["settings", "settings-compare", "populated", "populated-compare"]
        for first in (None, "reference", "candidate"):
            with self.subTest(first=first):
                self.assertEqual(self.focused("settings", first=first), (sequence, ["PASS", "PASS"], "UNVERIFIED"))
        for error in ("capture order", "capture exit", "compare exit", "comparison order", "missing", "identity"):
            with self.subTest(error=error):
                states = ["FAIL", "PASS"] if error in ("capture order", "capture exit", "compare exit") else ["PASS", "FAIL"]
                self.assertEqual(self.focused("settings", first="candidate", issue=error), (sequence, states, "FAIL"))
        self.assertEqual(self.focused("settings", issue="permissions"), ([], ["BLOCKED", "BLOCKED"], "BLOCKED"))

    def test_recovery_stays_separate_and_checks_order(self):
        self.assertEqual(self.focused("recovery"), (["recovery"], ["PASS"], "UNVERIFIED"))
        self.assertEqual(self.focused("recovery", issue="reversed"), (["recovery"], ["FAIL"], "FAIL"))
        self.assertEqual(self.focused("recovery", issue="observer"), (["recovery"], ["FAIL"], "FAIL"))


class ReleaseChecks(unittest.TestCase):
    def setUp(self):
        work = tempfile.TemporaryDirectory()
        self.addCleanup(work.cleanup)
        self.addCleanup(setattr, sys, "path", sys.path[:])
        self.work = Path(work.name).resolve()
        self.ref, self.cand, self.out = [self.work / name for name in ("정식 버전", "candidate", "out")]
        self.ref.mkdir()
        self.cand.mkdir()
        self.inputs = ["--reference", str(self.ref), "--candidate", str(self.cand), "--output", str(self.out)]

    def invoke(self, *args):
        with redirect_stdout(io.StringIO()), redirect_stderr(io.StringIO()):
            return tool.main(list(args))

    def test_all_five_plans_run_without_devices_or_inputs(self):
        self.assertEqual(set(tool.TARGETS), {"macos-arm64", "macos-x86_64", "windows-arm64",
                                             "windows-x64", "iphone"})
        for target in tool.TARGETS:
            with self.subTest(target=target):
                p = subprocess.run([sys.executable, "-IB", str(KIT / "run.py"),
                                    "--platform", target, "--plan"], cwd=self.work, capture_output=True,
                                   timeout=20)
                self.assertEqual(p.returncode, 0, p.stderr)
                self.assertTrue(p.stdout.strip())
        self.assertEqual(set(self.work.iterdir()), {self.ref, self.cand})

    def test_gate_graph(self):
        doc = json.loads((KIT / "gates.json").read_bytes())
        gates = {row["id"]: row for row in doc["gates"]}
        self.assertEqual(set(gates), set(range(1, 24)))
        self.assertEqual(set(doc["tracks"]), set("ABCDEFGH"))
        self.assertEqual(self.invoke("--status"), 0)
        for n, row in gates.items():
            self.assertEqual(self.invoke("--gate", str(n)), 0)
            for field in ("state", "name", "tracks", "remaining", "exitCriteria", "environment",
                          "code", "commits", "result", "evidence"):
                self.assertTrue(row[field], (n, field))
            self.assertLessEqual(set(row["tracks"]), set(doc["tracks"]))
            if row["state"] == "외부 환경에 의해 차단":
                self.assertTrue(row["externalBlocker"])
            stack, seen = list(row["dependsOn"]), set()
            while stack:
                dep = stack.pop()
                self.assertNotEqual(n, dep)
                if dep not in seen:
                    stack.extend(gates[dep]["dependsOn"])
                    seen.add(dep)
            if row["state"] == "검증 완료":
                self.assertTrue(all(gates[d]["state"] == row["state"] for d in seen))

    def test_desktop_needs_explicit_isolation_and_native_process(self):
        with patch.object(tool, "host", return_value="macos-arm64"):
            with self.assertRaises(SystemExit):
                self.invoke("--platform", "macos-arm64", *self.inputs)
            with self.assertRaises(SystemExit):
                self.invoke("--platform", "windows-x64", "--isolated-desktop", *self.inputs)
        self.assertFalse(self.out.exists())

    def test_protect_inputs_and_existing_directories(self):
        for dest in (self.cand, self.cand / "nested", self.ref / "out"):
            with self.assertRaises(SystemExit):
                self.invoke("--platform", "iphone", *self.inputs[:-1], str(dest))
        with self.assertRaises(SystemExit):
            self.invoke("--platform", "iphone", "--reference", str(self.ref), "--candidate", str(self.ref))
        self.assertFalse(list(self.cand.iterdir()))
        self.assertFalse(list(self.ref.iterdir()))

    def test_incomplete_phone_input_is_blocked_and_verifiable(self):
        self.assertEqual(self.invoke("--platform", "iphone", *self.inputs), 2)
        self.assertEqual(self.invoke("--verify", str(self.out)), 2)
        orig = (self.out / "report.json").read_bytes()
        self.assertNotIn(str(self.ref).encode(), orig)
        self.assertNotIn(str(self.cand).encode(), orig)
        with self.assertRaises(SystemExit):
            self.invoke("--platform", "iphone", *self.inputs)
        self.assertEqual((self.out / "report.json").read_bytes(), orig)

    def test_any_failure_wins_and_tampering_is_detected(self):
        def collect(args, root, out):
            (out / "original").write_bytes(b"fixture")
            return {"checks": [dict(name=s, status=s, detail="fixture")
                               for s in ("UNVERIFIED", "BLOCKED", "FAIL", "PASS")]}
        with patch.object(tool.importlib, "import_module") as load:
            load.return_value.run.side_effect = collect
            load.return_value.__file__ = __file__
            self.assertEqual(self.invoke("--platform", "iphone", *self.inputs), 1)
        report = json.loads((self.out / "report.json").read_bytes())
        self.assertEqual(report["status"], "FAIL")
        self.assertIn("original", report["evidenceSHA256"])
        with self.assertRaises(ValueError):
            (self.out / "original").write_bytes(b"changed")
            tool.verify(self.out)
        (self.out / "original").unlink()
        self.assertEqual(self.invoke("--verify", str(self.out)), 1)

    def test_new_artifact_and_changed_verdict_invalidate_inventory(self):
        self.assertEqual(self.invoke("--platform", "iphone", *self.inputs), 2)
        extra = self.out / "unrecorded"
        extra.touch()
        self.assertEqual(self.invoke("--verify", str(self.out)), 1)
        extra.unlink()
        path = self.out / "report.json"
        report = json.loads(path.read_bytes())
        report["status"] = "PASS"
        path.write_text(json.dumps(report))
        self.assertEqual(self.invoke("--verify", str(self.out)), 1)

    def test_even_rehashed_partial_pass_is_invalid(self):
        self.assertEqual(self.invoke("--platform", "iphone", *self.inputs), 2)
        path = self.out / "report.json"
        report = json.loads(path.read_bytes())
        report["status"] = "PASS"
        report["results"]["checks"] = [dict(name="only one", status="PASS", detail="incomplete")]
        path.write_text(json.dumps(report))
        (self.out / "report.sha256").write_bytes((tool.digest(path) + "\n").encode("ascii"))
        self.assertEqual(self.invoke("--verify", str(self.out)), 1)

    def test_windows_exe_and_public_source_roots_are_read_only(self):
        source = self.work / "source"
        source.mkdir()
        for folder in (self.cand, self.ref):
            (folder / "CodeRim.exe").touch()
        with patch.object(tool, "host", return_value="windows-x64"):
            migration = self.work / "migration"
            (migration / "Scripts/rust_migration").mkdir(parents=True)
            for folder in (self.cand, self.ref, source, migration):
                with self.assertRaises(SystemExit):
                    self.invoke("--platform", "windows-x64", "--isolated-desktop", "--repo", str(migration), "--reference-source",
                                str(source), "--reference", str(self.ref / "CodeRim.exe"), "--candidate",
                                str(self.cand / "CodeRim.exe"), "--output", str(folder / "results"))
                self.assertFalse((folder / "results").exists())

    def test_tray_output_cannot_create_or_enter_the_feed(self):
        sys.path.insert(0, str(KIT))
        import windows_pair
        kit = self.work / "kit"
        script = kit / "Scripts/rust_migration/release_checks/windows.py"
        for override, feed in (({}, kit / "packages"), ({"CODERIM_TRAY_FEED": str(self.work / "feed")}, self.work / "feed")):
            for present in (False, True):
                if present:
                    feed.mkdir(parents=True)
                with (self.subTest(feed=feed, exists=present),
                      patch.dict(os.environ, override, clear=True), patch.object(win, "__file__", str(script)),
                      patch.object(tool, "host", return_value="windows-x64"),
                      patch.object(tool.importlib, "import_module", return_value=win),
                      patch.object(windows_pair, "_fixed", return_value=True) as fixed, patch.object(win, "run") as run,
                      self.assertRaises(SystemExit)):
                    self.invoke("--platform", "windows-x64", "--isolated-desktop", "--reference-source", str(self.work / "src"),
                                *self.inputs[:-1], str(feed / "sub" / "output"))
                fixed.assert_called_once_with(feed, new=True)
                run.assert_not_called()
                self.assertEqual(feed.exists(), present)
                self.assertFalse((feed / "sub").exists())

    def test_tray_receipt_requires_the_helper_and_feed_even_if_rehashed(self):
        sys.path.insert(0, str(KIT))
        import windows_pair
        feed = self.work / "feed"
        feed.mkdir()

        def collect(args, root, out):
            self.assertEqual(args.tray_feed, feed)
            (out / "tray.json").write_text("{}")
            return {"checks": [win._row("package", "BLOCKED", "fixture"), win._row(win.TRAY_NAME, "PASS", "fixture")]}

        with (patch.dict(os.environ, {"CODERIM_TRAY_FEED": str(feed)}),
              patch.object(tool, "host", return_value="windows-arm64"),
              patch.object(tool.importlib, "import_module", return_value=win),
              patch.object(windows_pair, "_fixed", return_value=True), patch.object(win, "run", side_effect=collect)):
            self.assertEqual(self.invoke("--platform", "windows-arm64", "--isolated-desktop",
                                         "--reference-source", str(self.work / "src"), *self.inputs), 2)
        path = self.out / "report.json"
        original = path.read_bytes()
        saved = json.loads(original)
        self.assertEqual(saved["schema"], 2)
        self.assertEqual(saved["toolSHA256"]["windows_pair.py"], tool.digest(KIT / "windows_pair.py"))
        self.assertEqual(saved["results"]["trayInputs"],
                         {"verifier": saved["toolSHA256"]["windows_pair.py"], "expectedFeed": windows_pair.FEED})
        self.assertEqual(self.invoke("--verify", str(self.out)), 2)

        def rewrite(record):
            path.write_text(json.dumps(record))
            (self.out / "report.sha256").write_bytes((tool.digest(path) + "\n").encode("ascii"))
            return self.invoke("--verify", str(self.out))

        for change in ("missing verifier", "missing feed", "wrong feed", "missing metadata", "wrong tool",
                       "wrong both", "missing tool", "wpf", "downgrade"):
            item = json.loads(original)
            inputs = item["results"]["trayInputs"]
            tools = item["toolSHA256"]
            if change == "missing verifier":
                del inputs["verifier"]
            elif change == "missing feed":
                del inputs["expectedFeed"]
            elif change == "wrong feed":
                inputs["expectedFeed"] = "0" * 64
            elif change == "missing metadata":
                del item["results"]["trayInputs"]
            elif change in ("wrong tool", "wrong both"):
                tools["windows_pair.py"] = "0" * 64
                if change == "wrong both":
                    inputs["verifier"] = tools["windows_pair.py"]
            elif change == "missing tool":
                del tools["windows_pair.py"]
            elif change == "wpf":
                item["results"]["physicalWpfOnly"] = True
            else:
                item["schema"] = 1
                del item["results"]["trayInputs"], tools["windows_pair.py"]
            with self.subTest(change=change):
                self.assertEqual(rewrite(item), 1)
        (self.out / "tray.json").unlink()
        no_evidence = json.loads(original)
        del no_evidence["evidenceSHA256"]["tray.json"]
        self.assertEqual(rewrite(no_evidence), 1)
        no_evidence["schema"] = 1
        del no_evidence["results"]["trayInputs"], no_evidence["toolSHA256"]["windows_pair.py"]
        self.assertEqual(rewrite(no_evidence), 1)
        (self.out / "tray.json").write_text("{}")
        legacy = json.loads(original)
        legacy["schema"] = 1
        legacy["toolSHA256"]["run.py"] = "b" * 64
        del legacy["results"]["trayInputs"], legacy["toolSHA256"]["windows_pair.py"]
        self.assertEqual(rewrite(legacy), 2)

    def test_windows_without_reference_source_keeps_the_package_only_report(self):
        with (patch.dict(os.environ, {"CODERIM_TRAY_FEED": "unused"}),
              patch.object(tool, "host", return_value="windows-x64"),
              patch.object(tool.importlib, "import_module", return_value=win),
              patch.object(win, "tray_feed", side_effect=AssertionError("Not requested")),
              patch.object(win, "run", return_value={"checks": [win._row("tray", "BLOCKED", "fixture")]})):
            self.assertEqual(self.invoke("--platform", "windows-x64", "--isolated-desktop", *self.inputs), 2)
        saved = json.loads((self.out / "report.json").read_bytes())
        self.assertEqual(saved["schema"], 1)
        self.assertNotIn("windows_pair.py", saved["toolSHA256"])
        self.assertNotIn("trayInputs", saved["results"])
        self.assertEqual(self.invoke("--verify", str(self.out)), 2)

    def test_wpf_only_requires_a_separate_native_windows_session(self):
        sha = "2" * 40
        args = ["--wpf-only", sha, str(self.work)]
        for platform in ("windows-x64", "windows-arm64"):
            self.assertEqual(self.invoke("--platform", platform, *args, "--plan"), 0)
        for flags in (["--platform", "iphone", *args], ["--platform", "macos-arm64", *args],
                      ["--platform", "windows-x64", "--reference-source", str(self.work), *args],
                      *[["--platform", "windows-arm64", "--wpf-only", rev, str(self.work)]
                        for rev in ("HEAD", "2" * 39, "X" * 40, win.PUBLIC)]):
            with self.subTest(flags=flags), self.assertRaises(SystemExit):
                self.invoke(*flags, "--plan")
        sys.path.insert(0, str(KIT))
        import windows_pair
        with (patch.object(tool, "host", return_value="windows-x64"),
              patch.object(windows_pair, "preflight", return_value=self.work)):
            with self.assertRaises(SystemExit):
                self.invoke(*args, *self.inputs)
            with self.assertRaises(SystemExit):
                self.invoke("--isolated-desktop", *args, *self.inputs)  # output inside feed
            missing = self.work / "missing"
            with self.assertRaises(SystemExit):
                self.invoke("--isolated-desktop", "--wpf-only", sha, str(missing), *self.inputs)
            self.assertFalse(self.out.exists())

    def test_online_wpf_preflight_stops_before_any_argument_path_access(self):
        sys.path.insert(0, str(KIT))
        import windows_pair
        with (patch.object(tool, "host", return_value="windows-x64"),
              patch.object(windows_pair, "preflight", side_effect=ValueError),
              patch.object(Path, "resolve", side_effect=AssertionError("premature resolution")),
              patch.object(Path, "exists", side_effect=AssertionError("premature lookup")),
              self.assertRaises(SystemExit)):
            self.invoke("--platform", "windows-x64", "--isolated-desktop", "--wpf-only", "2" * 40,
                        str(self.work), *self.inputs)

    def test_only_wpf_supplement_preflights_packages_and_never_runs_smoke(self):
        feed = self.work / "feed"
        feed.mkdir()
        args = ["--platform", "windows-x64", "--isolated-desktop", "--wpf-only", "a" * 40, str(feed), *self.inputs]
        host = SimpleNamespace(platform="win32", getwindowsversion=lambda: SimpleNamespace(build=22621))
        with (patch.object(tool, "host", return_value="windows-x64"),
              patch.object(win, "sys", host), patch.object(win, "_clean_desktop", return_value=True),
              patch.object(win, "_package", side_effect=[{"CodeRim.exe": "a"}, {"CodeRim.exe": "b", win.BRIDGE: "f" * 64}]),
              patch.object(win, "_file_version", return_value=(2, 1, 41, 0)),
              patch.object(win, "_reference_inventory", return_value=True) as public,
              patch.object(win, "_candidate_inventory", return_value="verified fixture") as candidate,
              patch.object(tool.importlib, "import_module", return_value=win),
              patch.object(win, "_smoke") as smoke, patch.object(win, "_tray") as tray):
            sys.path.insert(0, str(KIT))
            import windows_pair
            with (patch.object(windows_pair, "preflight", return_value=self.work),
                  patch.object(windows_pair, "run", side_effect=ValueError("private test path")) as compare):
                self.assertEqual(self.invoke(*args), 1)
            compare.assert_called_once()
            public.assert_called_once()
            candidate.assert_called_once()
            smoke.assert_not_called()
            tray.assert_not_called()
        report = (self.out / "report.json").read_text()
        self.assertNotIn("private test path", report)
        self.assertTrue(json.loads(report)["results"]["physicalWpfOnly"])
        self.assertIn("windows_pair.py", json.loads(report)["toolSHA256"])
        with redirect_stdout(io.StringIO()):
            self.assertEqual(tool.verify(self.out), 1)

    def test_bad_collection_never_passes(self):
        for checks in [[], [{"name": "missing", "status": "PASS"}], [None],
                       [{"name": "x", "status": "SKIPPED", "detail": "y"}]]:
            with self.assertRaises(ValueError):
                tool.status(checks)
        with patch.object(tool.importlib, "import_module") as load:
            load.return_value.__file__ = __file__
            load.return_value.run.side_effect = TimeoutError("private local details")
            self.assertEqual(self.invoke("--platform", "iphone", *self.inputs), 1)
        self.assertNotIn(b"private local details", (self.out / "report.json").read_bytes())

    def test_links_cannot_escape_inventory(self):
        try:
            (self.cand / "link").symlink_to(self.ref, target_is_directory=True)
        except OSError:
            self.skipTest("Link creation is unavailable")
        with self.assertRaises(ValueError):
            tool.fingerprints(self.cand)
        with self.assertRaises(SystemExit):
            self.invoke("--platform", "iphone", "--reference", str(self.cand / "link"),
                        "--candidate", str(self.cand))


if __name__ == "__main__":
    unittest.main()

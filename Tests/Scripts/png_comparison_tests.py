#!/usr/bin/env python3
"""Exercise the real libpng decoder used by the desktop and phone comparisons."""
from pathlib import Path
import runpy
import shlex
import struct
import subprocess
import sys
import tempfile
import unittest
import zlib

ROOT = Path(__file__).resolve().parents[2]
TOOLS = ROOT / "Scripts/rust_migration/ui_comparison"
sys.path.insert(0, str(TOOLS))
import pixels


def chunk(tag, data):
    body = tag + data
    return struct.pack(">I", len(data)) + body + struct.pack(">I", zlib.crc32(body))


def image(red=241, gamma=100000, alpha=None, level=6):
    first = bytes([red, 57, 61])
    second = bytes([52, 44, 4])
    if alpha is not None:
        first += bytes([alpha])
        second += b"\xff"
    header = struct.pack(">IIBBBBB", 2, 1, 8, 2 if alpha is None else 6, 0, 0, 0)
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header) + chunk(b"gAMA", struct.pack(">I", gamma))
            + chunk(b"IDAT", zlib.compress(b"\0" + first + second, level)) + chunk(b"IEND", b""))


class Screenshots(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        directory = tempfile.TemporaryDirectory()
        cls.addClassCleanup(directory.cleanup)
        cls.root = Path(directory.name)
        cls.decoder = cls.root / "decode"
        cls.raw = cls.root / "pixels"
        cls.left, cls.right = cls.root / "a.png", cls.root / "b.png"
        flags = shlex.split(subprocess.check_output(["pkg-config", "--cflags", "--libs", "libpng"], text=True))
        subprocess.run(["cc", "-O2", TOOLS / "decode_rgba.c", "-o", cls.decoder, *flags], check=True)

    def compare(self, a, b):
        self.left.write_bytes(a)
        self.right.write_bytes(b)
        return pixels.difference(self.decoder, self.left, self.right, self.raw)

    def test_gamma_must_not_round_away_original_channels(self):
        for red in (241, 242, 244):
            with self.subTest(red=red):
                result = self.compare(image(red), image(red + 1))
                self.assertEqual(result["changedPixels"], 1)
                self.assertEqual(result["bounds"], [0, 0, 0, 0])

    def test_straight_alpha_including_hidden_color(self):
        for alpha in (0, 1, 127, 255):
            with self.subTest(alpha=alpha):
                self.left.write_bytes(image(alpha=alpha))
                size, data = pixels.decode(self.decoder, self.left, self.raw)
                self.assertEqual(size, (2, 1))
                self.assertEqual(data, bytes([241, 57, 61, alpha, 52, 44, 4, 255]))
        self.assertEqual(self.compare(image(alpha=254), image(alpha=255))["changedPixels"], 1)
        self.assertEqual(self.compare(image(), image(alpha=255, level=0))["changedPixels"], 0)

    def test_corrupt_screenshot_cannot_reuse_a_previous_output(self):
        good = image()
        self.compare(good, good)
        for name, invalid in {
            "no-end": good[:-12],
            "end-crc": good[:-1] + bytes([good[-1] ^ 1]),
            "pixel-crc": good[:-13] + bytes([good[-13] ^ 1]) + good[-12:],
            "gamma-crc": good[:48] + bytes([good[48] ^ 1]) + good[49:],
            "trailing": good + b"x",
        }.items():
            with self.subTest(name=name):
                self.right.write_bytes(invalid)
                result = subprocess.run([self.decoder, self.right, self.raw], capture_output=True)
                self.assertNotEqual(result.returncode, 0)
                self.assertEqual(result.stdout, b"")

    def test_animated_and_recoverable_streams_are_not_still_frames(self):
        good = image()
        start, end = good[:33], good[-12:]
        raw = b"\0\xf1\x39\x3d\x34\x2c\x04"
        data = chunk(b"IDAT", zlib.compress(raw))
        animation = chunk(b"acTL", struct.pack(">II", 2, 0))
        def frame(number):
            return chunk(b"fcTL", struct.pack(">IIIIIHHBB", number, 2, 1, 0, 0, 1, 10, 0, 0))
        animated = (start + animation + frame(0) + data + frame(1)
                    + chunk(b"fdAT", struct.pack(">I", 2) + zlib.compress(b"\0\x01" + raw[2:])) + end)
        for name, invalid in {
            "animation": animated,
            "late-animation": start + data + animation + end,
            "late-gamma": start + data + chunk(b"gAMA", struct.pack(">I", 45455)) + end,
            "long-end": start + data + chunk(b"IEND", b"x"),
            "extra-compressed": start + chunk(b"IDAT", zlib.compress(raw) + b"x") + end,
            "extra-sample": start + chunk(b"IDAT", zlib.compress(raw + b"x")) + end,
            "critical": start + chunk(b"FRAM", b"x") + data + end,
        }.items():
            with self.subTest(name=name):
                self.right.write_bytes(invalid)
                result = subprocess.run([self.decoder, self.right, self.raw], capture_output=True)
                self.assertNotEqual(result.returncode, 0)
                self.assertEqual(result.stdout, b"")

    def test_settings_keep_other_differences_in_a_color_mismatch(self):
        compare = runpy.run_path(str(TOOLS.parent / "settings-window/compare.py"))["compare_pane"]
        fixtures = self.root / "settings"
        for i, side in enumerate(("reference", "candidate")):
            pane = fixtures / side / "Light"
            pane.mkdir(parents=True)
            (pane / "general.ax.txt").write_text(side)
            for suffix in ("", ".repeat"):
                (pane / ("general" + suffix + ".png")).write_bytes(image(241 + i, 45455 if i else 100000))
        result = compare(fixtures, "Light", "general", self.decoder, self.root)
        self.assertTrue(result["colorMismatch"])
        self.assertFalse(result["axEqual"])
        self.assertEqual(result["between"]["changedPixels"], 1)
        for side in ("reference", "candidate"):
            self.assertEqual(result[side + "Repeat"]["changedPixels"], 0)

    def test_same_channels_with_different_transfer_are_not_equivalent(self):
        with self.assertRaises(ValueError):
            self.compare(image(), image(gamma=45455))

    def test_search_cache_does_not_collapse_different_color_metadata(self):
        report = runpy.run_path(str(TOOLS.parent / "mobile-provider-search/compare-frames.py"))["frame_report"]
        names = ["first", "second"]
        captures = {"search": {name: dict(size=[2, 1], sha256="same", colorSHA256=name) for name in names}}
        result = report({}, names, captures, {}, self.root, {})
        self.assertFalse(result["exact"])
        self.assertIsNone(result["differentPixels"]["search"]["first vs second"])

    def test_one_corrupt_phone_record_keeps_the_other_pixel_failure(self):
        phone = runpy.run_path(str(TOOLS.parent / "release_checks/iphone.py"))
        folders = [self.root / role for role in ("reference", "candidate")]
        for i, folder in enumerate(folders):
            screens = folder / "screens"
            screens.mkdir(parents=True)
            (screens / "dashboard.png").write_bytes(image(red=241 + i))
            (screens / "settings.png").write_bytes(image() if not i else image()[:-12])
            (screens / "providers.png").write_bytes(image(gamma=45455 if i else 100000))
            (screens / "search.png").write_bytes(image(level=i))
        results = {r["screen"]: r for r in phone["images"](folders, ROOT, self.root)}
        self.assertEqual(results["dashboard.png"]["changedPixels"], 1)
        self.assertTrue(results["settings.png"].get("blocked"))
        self.assertTrue(results["providers.png"].get("blocked"))
        self.assertEqual(results["search.png"]["changedPixels"], 0)


if __name__ == "__main__":
    unittest.main()

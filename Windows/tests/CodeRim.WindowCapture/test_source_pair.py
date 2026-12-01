import hashlib
import struct
import tempfile
import unittest
import zlib
from pathlib import Path

from source_pair import DENSE_SESSION, SESSION_END, compare, save_owned_png, settled_session_frame


def sample(frame="window", desktop="physical", different=0):
    backing = {"status": "fixture-not-visible"} if desktop is None else {
        "status": "controlled-frame-compared", "before": {"Complete": True, "Target": 1},
        "after": {"Complete": True, "Target": 1}, "physicalBgrSha256": desktop,
        "different": different, "exact": different == 0}
    return {"Width": 1, "Height": 1, "X": 0, "Y": 0, "fullClient": True,
            "independent": {"bgraSha256": frame, "varied": True}, "backing": backing}


class SessionListCapture(unittest.TestCase):
    def settle(self, *samples):
        return settled_session_frame(iter(samples).__next__)

    def test_each_surface_must_repeat_independently(self):
        result = self.settle(sample("a", "d"), sample("b", "d"), sample("b", "e"), sample("b", "e"))
        self.assertTrue(result["captureSettled"])
        self.assertEqual(len(result["captureSamples"]), 4)
        self.assertFalse(self.settle(*(sample(str(i)) for i in range(4)))["captureSettled"])

    def test_loss_of_geometry_or_ownership_fails(self):
        for change in ({"X": 1}, {"Height": 2}, {"fullClient": False}, {"independent": {}},
                       {"backing": {"status": "controlled-ownership-incomplete-after"}}, sample(desktop=None)):
            self.assertFalse(self.settle(sample(), {**sample(), **change})["captureSettled"])
        self.assertTrue(self.settle(sample(desktop=None), sample(desktop=None))["captureSettled"])
        self.assertTrue(self.settle(sample(desktop=None), sample(), sample())["captureSettled"])

    def test_dense_detail_requires_settled_surfaces_and_keeps_failed_blend(self):
        raw = bytes([12, 23, 34, 255])
        digest = hashlib.sha256(raw).hexdigest()
        with tempfile.TemporaryDirectory() as path:
            root, folder = Path(path), Path("views") / DENSE_SESSION
            for version in ("release", "candidate"):
                directory = root / version / folder
                directory.mkdir(parents=True)
                (directory / "owned-frame.bgra").write_bytes(raw)
            measurement = sample(digest, "same-physical-frame", different=1)
            settled = self.settle(measurement, measurement)
            record = compare(root, folder, settled, settled)
            self.assertTrue(record["capturesSettled"] and record["physicalPixelsEqual"] and record["compositorPixelsEqual"])
            self.assertFalse(record["bothBlendChecksExact"])
            self.assertNotIn("rowLayoutEqual", record)
            moving = {**settled, "captureSettled": False}
            self.assertFalse(compare(root, folder, settled, moving)["capturesSettled"])

    def test_stable_different_physical_pixels_still_fail_exact_comparison(self):
        raw = bytes([29, 7, 251, 255])
        digest = hashlib.sha256(raw).hexdigest()
        with tempfile.TemporaryDirectory() as path:
            root = Path(path)
            folder = Path("views") / SESSION_END
            results = []
            for version, desktop, different in (("release", "a", 1), ("candidate", "b", 0)):
                directory = root / version / folder
                directory.mkdir(parents=True)
                (directory / "owned-frame.bgra").write_bytes(raw)
                measurement = sample(digest, desktop, different)
                results.append({**self.settle(measurement, measurement), "rowLayout": {"id": "tail"}})
            record = compare(root, folder, *results)
            self.assertTrue(record["capturesSettled"] and record["rowLayoutEqual"] and record["compositorPixelsEqual"])
            self.assertFalse(record["physicalPixelsEqual"])
            self.assertFalse(record["bothBlendChecksExact"])
            results[1]["rowLayout"]["id"] = "other"
            self.assertFalse(compare(root, folder, *results)["rowLayoutEqual"])
            png = root / "owned" / "release.png"
            save_owned_png(root / "release" / folder, results[0], png)
            data = png.read_bytes()
            self.assertEqual(data[:8], b"\x89PNG\r\n\x1a\n")
            self.assertEqual(struct.unpack(">II", data[16:24]), (1, 1))
            length = struct.unpack(">I", data[33:37])[0]
            self.assertEqual(zlib.decompress(data[41:41 + length]), bytes([0, 251, 7, 29, 255]))
            (root / "release" / folder / "owned-frame.bgra").write_bytes(bytes(4))
            with self.assertRaises(RuntimeError):
                save_owned_png(root / "release" / folder, results[0], png)


if __name__ == "__main__":
    unittest.main()

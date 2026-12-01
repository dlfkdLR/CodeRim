"""Exercise both complete provider readings and the Rust projection's buffer contract."""
import ctypes
from datetime import timedelta
import json
import subprocess

from activity_cases import activity_cases


def compare_activity(build, library, day):
    end = day - timedelta(days=1)
    fixtures = list(activity_cases(end))
    wire = "".join(json.dumps(item) + "\n" for item in fixtures)
    sides = {}
    for side in ("public", "candidate"):
        text = subprocess.check_output(["dotnet", str(build / side / "Execution.dll"), "--activity-cases"],
                                       input=wire, text=True, timeout=240)
        sides[side] = [json.loads(line) for line in text.splitlines()]
    bridge = ctypes.CDLL(str(library.resolve()))
    project = bridge.cr_windows_openrouter_activity
    project.argtypes = [ctypes.c_char_p, ctypes.c_size_t, ctypes.c_char_p, ctypes.c_size_t,
                        ctypes.c_char_p, ctypes.c_void_p, ctypes.c_size_t]
    project.restype = ctypes.c_size_t
    date = str(end).encode()
    paths = ["/api/v1/credits", "/api/v1/key", "/api/v1/activity", "/api/v1/activity?date=" + str(end)]
    summary = []
    require_native = {"size-16", "size-17", "size-128", "size-512", "size-640", "merged-order",
                      "size-641", "size-1024", "size-1279", "size-1280", "large-split-overlap",
                      "size-bytes-393215", "size-bytes-393216", "exact-duplicates-across-pages"}
    require_fallback = {"size-0", "size-1", "size-15", "size-1281", "size-1536", "size-bytes-393217",
                        "requests-duplicate-conflict", "aggregate-only-requests-overflow"}
    result = ctypes.create_string_buffer(400000)
    for item, public, candidate in zip(fixtures, sides["public"], sides["candidate"], strict=True):
        name = item["name"]
        assert name == public["name"] and public == candidate and public["paths"] == paths, name
        history, latest = item["history"].encode(), item["latest"].encode()
        args = (history, len(history), latest, len(latest), date)
        written = project(*args, result, len(result))
        if written:
            assert len(json.loads(ctypes.string_at(result, written))["entries"]) == public["rows"], name
        guard = ctypes.create_string_buffer(b"keep")
        assert project(*args, guard, 1) == 0 and guard.value == b"keep", name
        assert name not in require_native or written, name
        assert name not in require_fallback or not written, name
        summary.append({"name": name, "digest": public["digest"], "entries": public["rows"],
                        "nativeProjection": bool(written)})
    return summary

"""Exercise both complete provider readings and ownership of the Rust projection."""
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
    project = bridge.cr_windows_openrouter_activity_utf16
    unit = ctypes.POINTER(ctypes.c_uint16)
    project.argtypes = [unit, ctypes.c_size_t, unit, ctypes.c_size_t, unit, ctypes.POINTER(ctypes.c_void_p)]
    project.restype = ctypes.c_size_t
    release = bridge.cr_windows_free_openrouter_activity
    release.argtypes = [ctypes.c_void_p, ctypes.c_size_t]
    release.restype = None

    def utf16(text):
        wire = text.encode("utf-16-le")
        return (ctypes.c_uint16 * (len(wire) // 2)).from_buffer_copy(wire)

    date = utf16(str(end))
    paths = ["/api/v1/credits", "/api/v1/key", "/api/v1/activity", "/api/v1/activity?date=" + str(end)]
    summary = []
    require_native = {"size-16", "size-17", "size-128", "size-512", "size-640", "merged-order",
                      "size-641", "size-1024", "size-1279", "size-1280", "large-split-overlap",
                      "size-bytes-393215", "size-bytes-393216", "exact-duplicates-across-pages"}
    require_fallback = {"size-0", "size-1", "size-15", "size-1281", "size-1536", "size-bytes-393217",
                        "requests-duplicate-conflict", "aggregate-only-requests-overflow"}
    for item, public, candidate in zip(fixtures, sides["public"], sides["candidate"], strict=True):
        name = item["name"]
        measured = candidate.pop("projection")
        assert public.pop("projection") is None
        assert name == public["name"] and public == candidate and public["paths"] == paths, name
        history, latest = utf16(item["history"]), utf16(item["latest"])
        args = (history, len(history), latest, len(latest), date)
        result = ctypes.c_void_p(1)
        written = project(*args, ctypes.byref(result))
        if written:
            try:
                assert result.value and len(json.loads(ctypes.string_at(result, written))["entries"]) == public["rows"], name
                if name == "size-16":
                    other = ctypes.c_void_p()
                    other_length = project(*args, ctypes.byref(other))
                    try:
                        assert other_length == written and other.value and result.value != other.value, name
                        assert ctypes.string_at(other, other_length) == ctypes.string_at(result, written), name
                    finally:
                        release(other, other_length)
            finally:
                release(result, written)
        else:
            assert result.value is None, name
        assert name not in require_native or written, name
        assert name not in require_fallback or not written, name
        if item.get("measureProjection"):
            assert measured and measured["accepted"] == (name == "date-as-identity-value"), name
            if not measured["accepted"]:
                # Rejecting these >300 KiB responses must not allocate a response-sized managed array.
                assert measured["allocated"] < 1024, (name, measured)
        summary.append({"name": name, "digest": public["digest"], "entries": public["rows"],
                        "nativeProjection": bool(written), "managedProjection": measured})
    return summary

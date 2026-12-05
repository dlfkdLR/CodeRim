"""Exercise canonical provider streams and the installed typed fallback on identical bytes."""
import copy
import json


def compact(document):
    return json.dumps(document, ensure_ascii=False, separators=(",", ":")).encode("utf-8")


def snapshot(ids, windows=1):
    providers = []
    for provider_id in ids:
        rows = [{"id": str(i), "name": f"Quota {i}", "durationMinutes": i,
                 "usedPercent": i % 101, "resetsAt": "2024-02-29T15:30:45+05:30"}
                for i in range(windows)]
        reading = {"id": provider_id, "state": "ready", "windows": rows}
        providers.append({"id": provider_id, "name": provider_id, "enabled": True,
                          "limits": reading, "cachedLimits": copy.deepcopy(reading)})
    return {"schemaVersion": 1, "generatedAt": "2024-02-29T00:00:00Z", "providers": providers}


def padded(payload, length):
    assert len(payload) <= length
    return payload + b" " * (length - len(payload))


def valid_streams(ids):
    small = snapshot(["codex", "claude"])
    wire = compact(small)
    for boundary in (64 * 1024, 2 * 1024**2, 8 * 1024**2):
        for delta in (-1, 0, 1):
            length = boundary + delta
            if length <= 8 * 1024**2:
                yield f"{length}-bytes", padded(wire, length)
    # Keep both providers in the result after the decoder has reused its scratch space.
    mixed_names = wire.replace(b'"name":"codex"', br'"na\u006de":"co\u0064ex \ud83e\uddea"')
    mixed_names = mixed_names.replace(b'"name":"claude"', br'"name":"clau\u0064e\nprovider"')
    for length in (65535, 65536):
        yield f"escaped-provider-names-{length}", padded(mixed_names, length)
    yield "zero-providers", padded(compact(snapshot([])), 65536)
    yield "seventy-providers", compact(snapshot(ids, 16))
    yield "512-windows", compact(snapshot(["codex"], 512))
    yield "large-active-and-cached-windows", compact(snapshot(ids[:32], 400))
    small["providers"][1]["enabled"] = False
    small["providers"][0]["cachedLimits"]["message"] = "Private fixture 🧪" * 5300
    reversed_keys = compact(dict(reversed(small.items()))).replace(b'"providers":', b'"provid\\u0065rs":')
    yield "providers-first-escaped-key", reversed_keys
    for codec, bom in (("utf-8", b"\xef\xbb\xbf"), ("utf-16-le", b"\xff\xfe"),
                       ("utf-16-be", b"\xfe\xff"), ("utf-32-le", b"\xff\xfe\0\0"),
                       ("utf-32-be", b"\0\0\xfe\xff")):
        yield codec, bom + reversed_keys.decode("utf-8").encode(codec)


def fallback_streams(ids):
    base = snapshot(["codex", "claude"])
    base["providers"][1]["enabled"] = False
    for key, value in (("name", ""), ("durationMinutes", -1), ("usedCount", 2**63),
                       ("remainingCount", False), ("usedPercent", -0.5), ("group", False),
                       ("accountLimitName", "a" * 257), ("displayValue", []),
                       ("resetsAt", "2024-02-30T01:02:03Z")):
        doc = copy.deepcopy(base)
        doc["providers"][1]["cachedLimits"]["windows"][0][key] = value
        yield "hidden-" + key, padded(compact(doc), 65536), 1
    for label, change in (("duplicate-window", lambda r: r["windows"].extend(r["windows"])),
                          ("bad-reading-id", lambda r: r.update(id="codex")),
                          ("bad-account", lambda r: r.update(account={"source": ""}))):
        doc = copy.deepcopy(base)
        change(doc["providers"][1]["limits"])
        yield label, padded(compact(doc), 65536), 1
    for label, doc in (("71-providers", snapshot([*ids, ids[0]], 10)),
                       ("513-windows", snapshot(["codex"], 513))):
        yield label, compact(doc), 1
    wire = compact(base)
    for label, payload, expected in (
            ("unknown-root-extension", wire[:-1] + b',"future":true}', 0),
            ("duplicate-header", wire.replace(b'"schemaVersion":1', b'"schemaVersion":2,"schemaVersion":1'), 0),
            ("escaped-duplicate-after-invalid",
             wire.replace(b'"durationMinutes":0', br'"durationMinutes":false,"durat\u0069onMinutes":0'), 1),
            ("nested-alias", wire.replace(b'"durationMinutes":0', b'"durationMinutes":0,"DurationMinutes":25'), 0),
            ("trailing-token", wire + b" false", 1),
            ("unsupported-schema", wire.replace(b'"schemaVersion":1', b'"schemaVersion":3'), 1)):
        yield label, padded(payload, 2 * 1024**2 + 1), expected
    yield "over-file-limit", padded(wire, 8 * 1024**2 + 1), 1

"""Synthetic response pairs for the bundled OpenRouter activity reader."""
from datetime import timedelta
import json
import math


def activity_cases(end):
    def encode(value):
        return json.dumps(value, ensure_ascii=True, separators=(",", ":"))

    def page(rows):
        return encode({"data": rows})

    def row(i):
        return dict(date=end.isoformat(), model=f"vendor/model-{i}", model_permaslug=f"vendor/model-{i}-v2",
                    endpoint_id=f"endpoint-{i}", provider_name="Vendor", workspace_id="workspace",
                    prompt_tokens=10, cached_tokens=3, completion_tokens=5, reasoning_tokens=2,
                    requests=1, usage=0.125, byok_usage_inference=0.02)

    def case(name, history, latest=None):
        return dict(name=name, history=page(history) if isinstance(history, list) else history,
                    latest=page(latest or []) if not isinstance(latest, str) else latest)

    seed = [row(i) for i in range(16)]
    for size in [0, 1, 15, 16, 17, 128, 512, 640, 641, 1024, 1279, 1280, 1281, 1536]:
        yield case(f"size-{size}", [row(i) for i in range(size)])
    yield case("large-split-overlap", [row(i) for i in range(720)], [row(i) for i in range(700, 1260)])
    yield dict(case("date-as-identity-value", [dict(row(i), provider_name="date") for i in range(720)]), measureProjection=True)
    padded = [row(i) for i in range(1280)]
    padded[-1]["completion_tokens_details"] = {"text_tokens": 5}
    yield dict(case("late-unknown-field", padded), measureProjection=True)
    escaped = page([row(i) for i in range(1281)]).replace('"date":', '"\\u0064ate":')
    yield dict(case("over-cap-with-escaped-keys", escaped), measureProjection=True)
    for when in [-366, -30, -29, -1, 0, 1]:
        yield case(f"cutoff-{when}", seed, [dict(row(20), date=(end + timedelta(days=when)).isoformat())])
    for value in ["0000-02-29", "0001-01-01", "1900-02-29", "2000-02-29", end.isoformat() + " 99:99:99",
                  " " + end.isoformat() + " ", "\u00a0" + end.isoformat(), end.isoformat() + "T00:00:00Z", None]:
        yield case(f"date-{value}", seed, [dict(row(20), date=value)])
    yield case("older-invalid-fields", seed, [dict(row(20), date="0001-01-01", requests=["ignored"])])
    yield case("merged-order", seed[8:], list(reversed(seed[:8])))
    yield case("exact-duplicates-across-pages", seed, list(reversed(seed)))
    for field in ("prompt_tokens", "completion_tokens", "reasoning_tokens", "requests", "usage", "byok_usage_inference"):
        for value in [None, True, False, "1", {}, [], -1, 0, 1, 2.5, 2**53 - 1, 2**53, 2**60, 1e-220, 1e308]:
            modified = dict(row(20), **{field: value})
            yield case(f"{field}-{encode(value)}", seed, [modified])
        missing = row(20)
        del missing[field]
        yield case(f"{field}-missing", seed, [missing])
        yield case(f"{field}-duplicate-conflict", seed, [dict(seed[0], **{field: 3})])
    for field in ("model", "model_permaslug", "endpoint_id", "provider_name", "workspace_id"):
        for value in [None, "", "  ", "other", "x" * 64, "x" * 65, "x" * 257, "😀", "e\u0301", 0, 1, True, [], {}]:
            yield case(f"identity-{field}-{encode(value)}", seed, [dict(seed[0], **{field: value})])
    for n in [-1074, -1022, -958, -100, -25, -1, 50, 1023]:
        center = 2.0**n
        for subcase, v in enumerate([math.nextafter(center, 0), center, math.nextafter(center, math.inf)]):
            yield case(f"cost-power-{n}-{subcase}", seed, [dict(row(20), usage=v, byok_usage_inference=0)])
    for lexical in ["-0", "1e-99999", "1e99999", "2.2250738585072014e-308", "5e-324", "1."+"0"*65+"1"]:
        raw = page([dict(row(20), usage="LEX", byok_usage_inference=0)]).replace('"LEX"', lexical)
        yield case(f"lexical-{lexical}", seed, raw)
    for field in ["usage", "requests", "model", "date"]:
        encoded = page(seed)
        prop = encode(field) + ":"
        yield case(f"repeated-key-{field}", encoded.replace(prop, prop + 'null,' + prop, 1))
    for invalid in ['{"data":', '[]', 'null', '{"data":null}', '{"data":[null]}', '{"data":{}}', '{"data":[[1]]}']:
        yield case(f"bad-first-{invalid}", invalid, seed)
        yield case(f"bad-last-{invalid}", seed, invalid)
    for depth in [1, 60, 61, 62, 63, 64, 65, 80]:
        raw = page(seed).replace('"cached_tokens":3', '"extra":' + '['*depth + '0' + ']'*depth, 1)
        yield case(f"unknown-metadata-depth-{depth}", raw)
    for cap in [2**53 - 1 - 15*16, 2**53 - 1 - 15*16 + 1]:
        yield case(f"aggregate-input-output-{cap}", seed, [dict(row(20), prompt_tokens=cap, completion_tokens=0, reasoning_tokens=0)])
    yield case("aggregate-only-requests-overflow", seed, [dict(row(20), requests=2**53 - 1)])
    yield case("partial-and-null-model", seed, [dict(row(20), model_permaslug=None, model=" \tname  ")])
    for limit in [192*1024-1, 192*1024, 192*1024+1, 384*1024-1, 384*1024, 384*1024+1]:
        first = page(seed)
        second = page([])
        yield case(f"size-bytes-{limit}", first.ljust(limit-len(second)), second)

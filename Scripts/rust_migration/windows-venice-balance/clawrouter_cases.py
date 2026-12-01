import base64
import json


def examples():
    budget = dict(configured=True, ledger="monthly", windowKey="budget-2026-12",
                  limitMicros=8750000, spentMicros=2301250, remainingMicros=6448750)
    summary = dict(requestCount=13, successCount=10, errorCount=3, inputTokens=85,
                   outputTokens=14, totalTokens=99, actualCostMicros=135001)

    def provider(i):
        return dict(provider=f"Model {i}", requestCount=5, successCount=3, errorCount=2,
                    totalTokens=i * 11, actualCostMicros=i * 14321)

    def body(budget_row=budget, summary_row=summary, providers=None):
        return json.dumps(dict(budget=budget_row, usage=dict(summary=summary_row,
                               providers=[provider(i) for i in range(12)] if providers is None else providers)))

    standard = body()
    cases = [{"Body": standard}]
    for field in ("limitMicros", "spentMicros", "remainingMicros", "windowKey", "ledger", "configured"):
        for value in (None, False, "", 0, -1, 7, 0.25, 10**15, "2026-00", "9999-12", "  monthly  "):
            cases.append({"Body": body(budget | {field: value})})
        cases.append({"Body": body({key: value for key, value in budget.items() if key != field})})
    for field in summary:
        for value in (0, -1, 0.25, 2**53 + 7, None, "6"):
            cases.append({"Body": body(summary_row=summary | {field: value})})
    for count in (0, 1, 19, 20, 21, 119, 120, 150):
        cases.append({"Body": body(providers=[provider(i) for i in range(count)])})
    for field, value in (("provider", ""), ("provider", "   "), ("provider", "  한글  "),
                         ("provider", None), ("successCount", None), ("actualCostMicros", -1)):
        cases.append({"Body": body(providers=[provider(2) | {field: value}])})
    cases.append({"Body": body(providers=[provider(2) | {"provider": name} for name in ("ä", "Z", "Aa", "aa")])})
    for url in (None, "", "https://clawrouter.openclaw.ai/", "https://example.invalid/path/v1",
                "https://example.invalid", "http://example.invalid", "bad origin"):
        for status in (200, 201, 204, 299, 300, 401, 403, 429, 503):
            cases.append({"Body": standard, "BaseUrl": url, "Status": status})
    for keys in ([None], [" "], ["fixture", None], ["first", "second"]):
        for base in (None, "https://example.invalid"):
            cases.append({"Body": standard, "Keys": keys, "BaseUrl": base})
    for key, values in (("Cancel", ["before", "inside"]), ("Error", ["io", "network", "timeout"]),
                        ("Declared", [2**21 - 1, 2**21 + 1]), ("Body", ["", "not json", "[]", "{}"]),
                        ("Raw", [base64.b64encode(b'\xff').decode()])):
        cases.extend({"Body": standard, key: value} for value in values)
    # The released engine can exhaust its per-read heap on a legal, padded
    # response. Retain every observed state and still compare requests and
    # the candidate's decoded data. Above the raw cap both sides must fail.
    large_outcomes = {}
    for status in (200, 401, 403):
        for size in (2**21 - 1, 2**21, 2**21 + 1):
            pad = size - len(standard)
            for prefix in (0, pad // 2, pad) if size == 2**21 else (0,):
                if size <= 2**21:
                    large_outcomes[len(cases)] = "Ready" if status == 200 else "NeedsAuth"
                cases.append({"Status": status, "Body": "\t" * prefix + standard + "\n" * (pad - prefix)})
    for pad in (" ", "\r", "\u00a0", "\u000b", "\ufeff"):
        cases.append({"Body": pad * 100 + standard + " " * 65536})
    cases.append({"Body": json.dumps(dict(json.loads(standard), large=" " * 65537))})
    return cases, large_outcomes

"""Response shapes for the official Synthetic script's local HTTP oracle."""
import base64
import json


def examples():
    named = {"plan": "Fixture", "rollingFiveHourLimit": {"remainingPercent": 0.75, "windowHours": 5, "resetAt": 1780000000.125},
             "weeklyTokenLimit": {"used": 21, "limit": 87, "windowDays": 7, "resetAt": "2026-06-12T15:18:40.328+04:30"},
             "search": {"hourly": {"percentUsed": 0.25, "windowMinutes": 60}}}
    body = json.dumps(named)
    cases = [{"Body": body}]
    for obj in [False, {}, [], None, {"quotas": [{"limit": 22}], "data": {"limits": [{"percent": 25}]}},
                {"weeklyTokenLimit": {"limit": 9}, "data": {"weeklyTokenLimit": {"percent": 13}}},
                {"data": {"search": {"hourly": {"usedPercent": 0.5}}, "plan_name": "  \ufeffPlus\u3000"}},
                {"quotas": [None, {"remaining": 2}, {"percent": 25}, {"percent": 1}, {"percent": 0},
                            {"used": 3, "remaining": 9, "maxCredits": "$3,000.25", "usedCredits": "$ 2"}]},
                {"quotas": {"\ue000": {"percent": 1}, "😀": {"percent": 12}, "z": {"percent": 55}}}]:
        cases.append({"Body": json.dumps(obj)})
    for key, values in {
        "resetAt": [None, 1000000000, 1000000001, 1780019111.125, 1000000000000, 1000000000001, "invalid", "Mar 2 2026",
                    "2026-02-31T01:02:03Z", "2026-03-02T15:04:33.9999-03:30", "0002-02-01T00:01:02Z"],
        "percentUsed": [0, 1, 1.0000000000000002, -2, 99.9999, True, None, "0x10000", "0b01", "1e-310", "  \ufeff 0.8 "],
        "window": ["2 h", "1.5 days", "..2m", "1. hours", ".25\ufeffhr", "1e2h", "1.0001minutes"],
        "periodSeconds": [29.999999999999993, 30, 30.000000000000004, -30, 1e22],
        "maxCredits": [0, "$", "$3,000.25", "", "   ", 2e-18, 1e25, True, "0Xffff", "0Xfffffff"]
    }.items():
        for value in values:
            cases.append({"Body": json.dumps({"weeklyTokenLimit": {key: value, "remainingPercent": 25, "renewAt": 1790000000}})})
    for key in ["percentUsed", "usedCredits", "maxCredits"]:
        cases.append({"Body": json.dumps({"weeklyTokenLimit": {"percentUsed": 0.5, "maxCredits": 12, key: -0.0}})})
    cases.append({"Body": json.dumps({"package": "\u0085", "data": {"tier": "\ufeffA\u0085", "weeklyTokenLimit": {"percent": 12}}})})
    for status in [200, 201, 301, 401, 403, 429, 500]:
        for payload in ["", "invalid", body]:
            cases.append({"Status": status, "Body": payload})
    for count in [65535, 65536, 65537, 2 * 1024 * 1024 + 1]:
        cases.append({"Body": body.ljust(count), "Declared": 5})
    for raw in [b'{"quotas":[{"percent":0,"percent":1}]}', b'{"quotas":[{"percent":1}],"unused":"\xff"}']:
        cases.append({"Raw": base64.b64encode(raw).decode()})
    for keys in [[None], [" "], ["fixture", " "], ["fixture", "rotation"]]:
        cases.append({"Body": body, "Keys": keys})
    for reason in ["timeout", "network", "io"]:
        cases.append({"Body": body, "Error": reason})
    for cancel in ["before", "inside"]:
        cases.append({"Body": body, "Cancel": cancel})
    return cases, {}

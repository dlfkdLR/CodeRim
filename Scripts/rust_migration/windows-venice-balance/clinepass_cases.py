"""Responses for the three limit windows in the bundled ClinePass provider."""
import base64
import itertools
import json
import math


def examples():
    windows = [
        {"type": "five_hour", "percentUsed": 34.125, "resetsAt": "2030-06-05T18:24:36.125Z"},
        {"type": "weekly", "percentUsed": 54.9, "resetsAt": "2030-06-10T12:30:40Z"},
        {"type": "monthly", "percentUsed": 9, "resetsAt": None},
    ]
    def body(payload):
        return {"Body": json.dumps(payload, separators=(",", ":"))}
    def limits(rows):
        return body({"success": True, "data": {"limits": rows}})
    cases = [limits(windows)]
    for count in range(4):
        cases.extend(limits(list(items)) for items in itertools.permutations(windows, count))
    first = windows[0]
    for value in [None, False, "50", [], {}, -1, -0.0, 0, 0.1, 1.01, math.ulp(0.0),
                  1e-310, 1e-100, 99.99999999999999, 100, 101.5, 1e300, -1e300]:
        cases.append(limits([first | {"percentUsed": value}]))
    for suffix in ["Z", "+00:00", "+05:30", "-08:00", "", "z", "+00"]:
        for fraction in ["", ".1", ".09", ".001", ".9999", ".1234567"]:
            cases.append(limits([first | {"resetsAt": "2000-02-29T20:23:59" + fraction + suffix}]))
    for date in ["0000-01-01", "0001-01-01", "0004-02-29", "0099-12-31", "0100-01-01", "1600-02-29",
                 "1900-02-29", "1969-12-31", "1970-01-01", "2000-02-29", "2031-02-29", "9999-12-31"]:
        for clock in ["T00:00:00.001Z", "T23:59:59.999+00:00"]:
            cases.append(limits([first | {"resetsAt": date + clock}]))
    for reset in [None, True, 1710000000, {}, [], "", "2030-06-05", "2030-06-05T24:00:00Z",
                  "2030-06-05T18:60:00Z", "2030-06-05T18:59:60Z", "2030-06-05T18:24:36.+00:00"]:
        cases.append(limits([first | {"resetsAt": reset}]))
    for field in first:
        cases.append(limits([{k: v for k, v in first.items() if k != field}]))
    for kind in ["future", "toString", "constructor", "__proto__", None, 12]:
        cases.append(limits([first | {"type": kind}, windows[1]]))
    for duplicate in [first | {"percentUsed": 8}, first | {"percentUsed": "invalid"}, first | {"resetsAt": "invalid"}]:
        cases.extend([limits([duplicate, first]), limits([first, duplicate])])
    for wrong in [None, False, [], 3, {}, {"limits": None}, {"limits": {}}]:
        cases.append(body({"success": True, "data": wrong}))
        cases.append(limits([wrong]))
    for flag in [False, None, 0, "true", []]:
        cases.append(body({"success": flag, "data": {"limits": windows}}))
    ordinary = cases[0]["Body"]
    for source in ["{", "null", "[]", "{}", ordinary.replace("34.125", "1e400"),
                   ordinary.replace("34.125", "-1e-500"), ordinary.replace("34.125", "34.1250000000000000000000000000000001"),
                   ordinary.replace('"percentUsed":34.125', '"percentUsed":3,"percentUsed":4'),
                   ordinary.replace('"five_hour"', '"five\\u005fhour"'),
                   ordinary.replace('"success":true', '"success":false,"success":true')]:
        cases.append({"Body": source})
    for raw in [b'\xef\xbb\xbf' + ordinary.encode(), b'\xff', ordinary.replace('"success"', '"x":"BAD","success"').encode().replace(b"BAD", b'\xff')]:
        cases.append({"Raw": base64.b64encode(raw).decode()})
    for status in [201, 204, 301, 400, 401, 403, 404, 429, 500, 503]:
        cases.append({"Body": ordinary, "Status": status})
    for keys in [[None], [""], [" "], ["a", ""], ["a", "b"]]:
        cases.append({"Body": ordinary, "Keys": keys})
    for reason in ["timeout", "network", "io"]:
        cases.append({"Body": ordinary, "Error": reason})
    for cancel in ["before", "inside"]:
        cases.append({"Body": ordinary, "Cancel": cancel})
    for length in [65535, 65536, 65537]:
        cases.append({"Body": ordinary.ljust(length)})
    cases.append({"Body": ordinary, "Declared": 2**21 + 1})
    return cases, {}

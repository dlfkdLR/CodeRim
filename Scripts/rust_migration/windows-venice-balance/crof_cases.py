"""Synthetic responses for Crof's official API-key reader."""
import base64
import json
import math


def examples():
    ordinary = {"credits": 12.345, "requests_plan": 100, "usable_requests": 86}
    def body(values):
        return {"Body": json.dumps(values, separators=(",", ":"))}
    cases = [body(ordinary)]
    amounts = [None, -41, -0.0, 0, 0.005, 1.005, 1.125, 2.625, 2.675, 5.999,
               math.nextafter(1.125, 0), math.nextafter(1.125, math.inf),
               1e-310, 2**53-1, 2**53, 1e18, 1e20, 1e21, 1e300, True, [], {}, "1"]
    for key in ordinary:
        cases.append(body({k: v for k, v in ordinary.items() if k != key}))
        for amount in amounts:
            cases.append(body(ordinary | {key: amount}))
    for cap in [0, 2, 7, 10, 20, 100, -7, 0.001]:
        for left in [0, -2, 1, 1.5, 3, 6.9999, 7, 14, 30, 200]:
            cases.append(body(ordinary | {"requests_plan": cap, "usable_requests": left}))
    for source in ['{}', 'null', 'false', '[]', '[5]', '"3"', '{', '{"credits":1,"credits":7}',
                   '{"credits":1,"requests_plan":1e400}', '{"credits":2,"unrelated":"\\ud800"}',
                   '{"credits":0.001,"requests_plan":null,"usable_requests":21}', '{"credits":1e-400}']:
        cases.append({"Body": source})
    for raw in [b'\xef\xbb\xbf{"credits":7}', b'{"credits":2,"unused":"\xff"}', b'\xfe\xff']:
        cases.append({"Raw": base64.b64encode(raw).decode()})
    for status in [201, 204, 301, 400, 401, 403, 404, 429, 500]:
        cases.append(body(ordinary) | {"Status": status})
    for keys in [[None], [""], [" "], ["key-a", ""], ["key-a", "key-b"]]:
        cases.append(body(ordinary) | {"Keys": keys})
    for error in ["timeout", "network", "io"]:
        cases.append(body(ordinary) | {"Error": error})
    for cancel in ["before", "inside"]:
        cases.append(body(ordinary) | {"Cancel": cancel})
    for size in [65535, 65536, 65537]:
        small = json.dumps(ordinary)
        cases.append({"Body": small + " " * (size - len(small))})
    cases.append(body(ordinary) | {"Declared": 2 * 1024 * 1024 + 1})
    return cases, {}

"""Exercise changes to resident views while Swift retains the same two search handles."""

import argparse
import hashlib
import json
import random
from pathlib import Path
from check import generate, run


def compare(directory):
    seed = random.Random(948261)
    base, queries = generate()
    rows = [dict(row) for row in base]
    steps = []
    for index in range(180):
        op = index % 9
        if op == 0:
            seed.shuffle(rows)
        elif op == 1 and rows:
            rows[0]["title"] = "Retitled-" + str(index)
        elif op == 2 and rows:
            rows[-1]["id"] = rows[0]["id"]
        elif op == 3 and rows:
            rows[len(rows) // 2]["time"] = 703748199.125 + index
        elif op == 4:
            rows.extend(dict(row) for row in base[:3])
        elif op == 5:
            rows = rows[min(len(rows), 10) :]
        elif op == 6:
            rows = list(reversed(rows))
        elif op == 7:
            rows = []
        else:
            rows = [dict(row) for row in base]
        steps.append(
            dict(
                rows=[dict(row) for row in rows],
                query=seed.choice(queries + ["Retitled", "2023"]),
                limit=seed.choice([0, 1, 5, 100, 1000]),
            )
        )
    job = dict(rows=[], queries=[], limit=5, steps=steps)
    result = []
    for arch in ["arm64", "x86_64"]:
        for locale, zone in [("de_DE", "Europe/Berlin"), ("ko_KR", "Asia/Seoul")]:
            reference = run(directory, arch, "release", job, locale, zone)
            for variant in ["previous", "candidate", "source"]:
                assert reference == run(directory, arch, variant, job, locale, zone), (
                    arch,
                    locale,
                    variant,
                )
            result.append(
                dict(
                    arch=arch,
                    locale=locale,
                    zone=zone,
                    steps=len(steps),
                    sha256=hashlib.sha256(reference).hexdigest(),
                )
            )
    (directory / "changes.json").write_text(json.dumps(result, indent=2) + "\n")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("directory", type=Path)
    compare(parser.parse_args().directory)

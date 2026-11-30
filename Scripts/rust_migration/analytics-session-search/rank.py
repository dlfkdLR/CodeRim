"""The public stable Swift ordering is observable for legacy localized ID spellings."""

import argparse
import hashlib
import json
from pathlib import Path
from check import run


def compare(directory):
    path = Path(__file__).with_name("canonical-rank.json")
    case = json.loads(path.read_text())
    results = []
    for arch in ["arm64", "x86_64"]:
        values = {
            side: run(directory, arch, side, case, "de_DE", "Europe/Berlin")
            for side in ["release", "previous", "candidate", "source"]
        }
        assert values["release"] == values["candidate"] == values["source"]
        prior, final = [
            json.loads(values[side])[0] for side in ["previous", "candidate"]
        ]
        assert [k for k, v in final.items() if prior[k] != v] == ["ranked"]
        results.append(
            dict(
                architecture=arch,
                rows=len(case["rows"]),
                sha256=hashlib.sha256(values["candidate"]).hexdigest(),
                differentPreviousOrdinals=[
                    i
                    for i, (x, y) in enumerate(zip(prior["ranked"], final["ranked"]))
                    if x != y
                ],
            )
        )
    (directory / "canonical-rank.json").write_text(json.dumps(results, indent=2) + "\n")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("directory", type=Path)
    compare(parser.parse_args().directory)

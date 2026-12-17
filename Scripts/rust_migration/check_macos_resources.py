"""Verify the hosted launch and idle artifacts without starting either application."""

import json
import os
from pathlib import Path

from check_macos_data_rollback import STABLE_EXECUTABLE_SHA256
from release_checks import macos


def check(hashes, first):
    if hashes["reference"] != STABLE_EXECUTABLE_SHA256 or hashes["candidate"] == hashes["reference"]:
        raise ValueError("Expected the published v2.1.41 executable and a distinct candidate")
    valid = True
    for name in ("launch", "idle"):
        try:
            report = json.loads(Path(name + ".json").read_bytes())
            if name == "launch":
                macos._launch_metrics(report, hashes, expected_first=first)
            else:
                macos._idle_metrics(report, hashes)
                status, detail = macos._energy_status(report["samples"])
                print(f"Energy {status}. {detail}")
        except (OSError, KeyError, TypeError, ValueError, OverflowError, AttributeError) as error:
            print(f"Invalid {name} report. {error}")
            valid = False
        else:
            print(f"Verified {name} sample consistency only.")
    return valid


if __name__ == "__main__":
    binaries = {side: macos._digest(Path(side) / "CodeRim.app/Contents/MacOS/CodeRim") for side in macos.SIDES}
    order = int(os.environ["GITHUB_RUN_NUMBER"]) + int(os.environ["GITHUB_RUN_ATTEMPT"])
    raise SystemExit(0 if check(binaries, "candidate" if order % 2 else "reference") else 1)

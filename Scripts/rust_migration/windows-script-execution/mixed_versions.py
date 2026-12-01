"""Exercise actual assemblies and native libraries installed in both upgrade orders."""
from datetime import timedelta
import hashlib
import json
import shutil
import subprocess

from activity_cases import activity_cases


def stage_mixed(root, current, previous):
    for name, host, library in [("new-host-old-library", "candidate", previous),
                                ("old-host-new-library", "previous", current)]:
        target = root / name
        shutil.copytree(root / host, target)
        shutil.copyfile(library, target / current.name)


def compare_mixed(root, day, library_name):
    wanted = {"size-1", "size-16", "size-128", "size-641", "size-1281", "exact-duplicates-across-pages",
              "late-unknown-field", "over-cap-with-escaped-keys", "requests-duplicate-conflict", "merged-order"}
    items = [case for case in activity_cases(day - timedelta(days=1)) if case["name"] in wanted]
    assert len(items) == len(wanted)
    for case in items:
        case.pop("measureProjection", None)
    wire = "".join(json.dumps(case) + "\n" for case in items)
    output = {}
    for name in ["public", "previous", "candidate", "new-host-old-library", "old-host-new-library"]:
        folder = root / name
        text = subprocess.check_output(["dotnet", str(folder / "Execution.dll"), "--activity-cases"],
                                       input=wire, text=True, timeout=120)
        rows = [json.loads(line) for line in text.splitlines()]
        assert [row["name"] for row in rows] == [case["name"] for case in items]
        if name == "public":
            reference = rows
        else:
            assert rows == reference, (name, [a["name"] for a, b in zip(rows, reference) if a != b])
        binaries = ["CodeRim.Core.dll", "CodeRim.UsageCore.dll"]
        if name != "public":
            binaries.append(library_name)
        output[name] = {"files": {file: hashlib.sha256((folder / file).read_bytes()).hexdigest() for file in binaries},
                        "readings": {row["name"]: row["digest"] for row in rows}}
    return output

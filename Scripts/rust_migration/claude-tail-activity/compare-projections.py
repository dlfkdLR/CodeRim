#!/usr/bin/env python3
"""Exercise slices, Unicode, restored data and mixed record shapes through each public tail query."""
import argparse
import base64
import hashlib
import json
from pathlib import Path
import random
import subprocess
import tempfile
from check import build, compare_activity, HERE


def inputs():
    rng = random.Random(31742)
    stamp = "2024-10-28T15:01:08.037Z"
    def encode(row):
        return json.dumps(row, ensure_ascii=False, separators=(",", ":")).encode()
    variants = [b"",b"{",b"null",b"23",b"[]",b"{}",b'\xff"assistant"',b'{"hello":"queue-operation"}']
    for side in [False, True, 1, 0, "true", None]:
        for timestamp in [stamp, "invalid", "2024-10-27T17:16:55Z", None]:
            for phase in ["user","system","assistant","continued-in","queue-operation"]:
                msg = {"model":rng.choice(["<synthetic>", "<\u0301", "모델", "s", "", None, 17]),"usage":{"speed":"fast"},
                       "stop_reason":rng.choice(["end_turn","tool_use","max_tokens","stop_sequence",None])}
                msg["content"] = rng.choice([None, {}, [], [0], [{"type":"thinking"}], [{"type":"redacted_thinking"}],
                    [{"text":"[Request interrupted by user here]"}], "[Request interrupted by user\u0307]", "[Request interrupted by user\n]", "猫"])
                row={"type":phase,"isSidechain":side,"subtype":"turn_duration","operation":"enqueue","message":msg,"timestamp":timestamp}
                variants.append(encode(row))
    for row in [dict(type="assistant",message=dict(model="",stop_reason="end_turn"),timestamp=stamp),
                dict(type="user",message=dict(content="[Request interrupted by user here]"),timestamp=stamp),
                dict(type="queue-operation",operation="enqueue",timestamp=stamp)]:
        data=encode(row)
        variants.extend([data, data.replace(b'"type"',br'"t\u0079pe"'), data.replace(b'{"type":',b'{"type":"unknown","type":'),
                         b'\xef\xbb\xbf'+data, data.decode().encode("utf-16"), data.decode().encode("utf-32"),
                         data[:-1]+b',"amount":1e300}',data[:-1]+b',}',data+b"\r"])
    for date in ["1969-12-31","1970-01-01","1999-12-31","2000-02-29","2001-01-01","2004-02-29",
                 "2024-03-10","2024-11-03","2038-01-19","2099-12-31","2100-01-01","2023-02-29"]:
        for fraction in ["",".0",".01",".123",".1239",".100456",".000000001",".999999999",".1111111111"]:
            for zone in ["Z","+08:45","-09:30","+14:00","+14:01","+0000"]:
                variants.append(encode(dict(type="queue-operation",operation="enqueue",
                                            timestamp=date+"T00:00:00"+fraction+zone)))
    cases=variants[:]
    for i in range(475):
        data=b"\n".join(rng.choices(variants,k=rng.randrange(1,44)))+(b"\n" if i%2 else b"")
        cases.append(data[rng.randrange(min(len(data),175)+1):] if i%3==0 else data)
    return [{"offset":rng.randrange(33),"base64":base64.b64encode(b).decode()} for b in cases]


def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--archive",required=True,type=Path)
    parser.add_argument("--arch",required=True,choices=["arm64","x86_64"])
    parser.add_argument("--include-activity", action="store_true", help="Also compare the file-backed readers using the same builds")
    args=parser.parse_args()
    with tempfile.TemporaryDirectory() as name:
        temp = Path(name)
        driver = None
        if not args.include_activity:
            driver = temp / "main.swift"
            # Keep the standalone comparison in a single Swift driver source.
            driver.write_bytes((HERE / "projections.swift").read_bytes() + b"\ntry writeProjections()\n")
        archive = args.archive.resolve(strict=True)
        bins = {side: build(temp / side, side, args.arch, archive, driver=driver, projections=args.include_activity)
                for side in ("release", "swift", "rust")}
        if args.include_activity:
            with tempfile.TemporaryDirectory(dir=temp) as scratch:
                compare_activity(Path(scratch), bins, args.arch)
        cases = inputs()
        wire = json.dumps(cases).encode()
        previous = None
        for side, exe in bins.items():
            rows = subprocess.check_output([exe, "--projections"], input=wire)
            if previous is not None and previous!=rows:
                diff=next((i,a,b) for i,(a,b) in enumerate(zip(json.loads(previous),json.loads(rows),strict=True)) if a!=b)
                raise ValueError(f"{side} differs in case {diff[0]}: {diff[1:]} fixture={cases[diff[0]]}")
            previous=rows
    print(json.dumps({"arch":args.arch,"cases":len(cases),"queriesPerImplementation":3*len(cases),
                      "sha256":hashlib.sha256(previous).hexdigest()}))


if __name__=="__main__":
    main()

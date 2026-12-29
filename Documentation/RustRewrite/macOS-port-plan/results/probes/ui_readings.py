"""Verify measured identifiers, hidden rows and headlines against all 181 historic entries."""
import argparse
import csv
import json
from collections import Counter
from pathlib import Path
from ui import BEFORE
from ui_report import table

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("projection", type=Path, help="limit-kinds.json produced by --self-test-catalog")
parser.add_argument("output", type=Path)
args = parser.parse_args()
actual = json.loads(args.projection.read_text())
by_index = {(r["provider"], r["index"]):r for r in actual}
with (BEFORE.parent / "features/readings.csv").open() as file:
    expected = list(csv.DictReader(file))
assert len(by_index) == len(actual) == len(expected) == 181
matched = []
for r in expected:
    key = (r["ID"], int(r["카드 순서"]))
    row = by_index[key]
    assert row["id"] == r["측정 ID"], key
    assert row["hidden"] == (r["공유 중 이 수치 숨김"] == "예"), key
    assert (row["kind"] == "Headline") == (r["추가 한도 끌 때 이 행 유지"] == "예"), key
    for field in ("label_ko", "label_en", "ko", "en"):
        assert row[field].strip(), (key, field)
    matched.append([*key, row["id"], row["kind"], int(row["hidden"]), row["label_ko"], row["ko"],
                    row["label_en"], row["en"]])
print("Matched", len(matched), Counter(row[3] for row in matched))
table(args.output, "provider index id kind hidden_in_sharing label_ko reading_ko label_en reading_en",matched)

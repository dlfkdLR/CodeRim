"""저장한 모션 표본의 요약값과 자료 연결을 검산한다. 앱 실행이나 이미지 재생성은 하지 않는다."""

import csv
import math
import re
import statistics
import struct
import zlib
from collections import Counter
from pathlib import Path

ROOT = Path(__file__).resolve().parent


def check(ok, message):
    if not ok:
        raise ValueError(message)


def load(name, expected):
    with (ROOT / (name + ".csv")).open(encoding="utf-8", newline="") as source:
        rows = list(csv.DictReader(source))
    check(len(rows) == expected, name + " 행 수 확인 필요")
    for row in rows:
        check(None not in row and None not in row.values(), name + " 열 수 확인 필요")
        for key, value in row.items():
            if key.endswith("_visible"):
                check(value == "false", name + " 비가시 조건 확인 필요")
    return rows


def validate_png(path):
    body = path.read_bytes()
    check(body.startswith(b"\x89PNG\r\n\x1a\n"), path.name)
    pos = 8
    while pos < len(body):
        size = struct.unpack_from(">I", body, pos)[0]
        end = pos + size + 8
        crc = struct.unpack_from(">I", body, end)[0]
        check(zlib.crc32(body[pos + 4:end]) == crc, path.name)
        pos = end + 4
    check(pos == len(body) and body[-8:-4] == b"IEND", path.name)


def validate_docs():
    linked, count = set(), 0
    for doc in (ROOT / "README.md", ROOT.parent / "motion.md"):
        markdown = doc.read_text(encoding="utf-8")
        for ref in re.findall(r"\]\(([^)]+)\)", markdown):
            target, _, anchor = ref.partition("#")
            path = (doc.parent / target).resolve()
            check(path.exists(), ref)
            if anchor.startswith("L"):
                size = len(path.read_text(encoding="utf-8").splitlines())
                check(0 < int(anchor[1:]) <= size, ref)
            linked.add(path)
            count += 1
    images = list(ROOT.glob("*.png"))
    for path in images:
        validate_png(path)
    for path in (ROOT / "README.md", *images, *ROOT.glob("*.csv")):
        check(path in linked, path.name + " 링크 없음")
    print(f"문서 링크 {count}개와 PNG {len(images)}개 확인")


def spring(milliseconds, response, damping):
    t = round(float(milliseconds)) / 1000
    w = math.tau / response
    v = w * math.sqrt(1 - damping**2)
    residual = math.exp(-damping*w*t) * (math.cos(v*t) + damping*w/v*math.sin(v*t))
    return max(0, min(1, 1 - residual))


def main():
    sizes = {
        "samples": 90, "edges": 75, "control": 247, "hits": 1092, "live": 165,
        "springs": 9, "gradient": 28, "package": 4, "ink": 34, "turn": 8, "sweep": 16,
    }
    d = {key: load(key, num) for key, num in sizes.items()}
    print(f"CSV {len(d)}개, 헤더 제외 {sum(sizes.values()):,}행")
    validate_docs()
    for row in d["package"]:
        check(row["packaged_png_sha256"] == row["isolated_png_sha256"], row["packaged_fixture"])
    for name in ("samples", "edges", "control"):
        for row in d[name]:
            check(row["swift_capture_ms"] == row["rust_sample_ms"], row["series"])

    def scenario(prefix):
        return [r for r in d["samples"] if r["series"].startswith(prefix + "-")]

    for key, label in [("A", "펼침"), ("B", "접기"), ("E", "반전")]:
        rows = scenario(key)
        depth = [abs(float(r["swift_depth"]) - float(r["rust_depth"])) for r in rows]
        overlap = statistics.median(float(r["mask_iou"]) for r in rows)
        print(f"{label} {len(rows)}쌍 · 깊이 평균 {statistics.mean(depth):.4f}pt, "
              f"최대 {max(depth):.2f}pt, 마스크 중앙값 {overlap:.2%}")

    for key, platform in [("C", "swift"), ("C", "rust"), ("F", "swift")]:
        for response, damping in [(0.50, 0.86), (0.18, 0.85)]:
            errors = []
            for row in scenario(key):
                observed = float(row[platform + "_card_alpha"])
                expected = spring(row["swift_capture_ms"], response, damping)
                errors.append(abs(observed - (expected if key == "C" else 1 - expected)))
            print(f"{key} {platform} · {response:.2f}초 스프링과의 평균 절대 오차 "
                  f"{statistics.mean(errors):.6f}")

    for ms in (80, 120, 160, 180, 200, 336, 700):
        results = Counter()
        for row in d["hits"]:
            if row["hit_mode"] == "center" and int(row["ms"]) == ms:
                hit = row["rust_hit"]
                if hit == "none":
                    results["없음"] += 1
                elif hit == "notch.ring." + row["swift_band"]:
                    results["동일"] += 1
                else:
                    results["인접"] += 1
        check(sum(results.values()) == 36, f"{ms}ms 입력 좌표 확인 필요")
        print(f"{ms}ms · 링 없음 {results['없음']}, 다른 링 {results['인접']}, 같은 링 {results['동일']}")

    for name, field in [("turn", "clockwise_deg"), ("sweep", "sweep_deg")]:
        peak = max(abs(float(r["swift_" + field]) - float(r["rust_" + field])) for r in d[name])
        print(f"{name} 최대 각도 차이 {peak:.4f}°")
    for row in d["gradient"]:
        if float(row["seconds"]) == 0.5:
            print(f"{row['palette']} 0.5초 · Swift {row['swift_clockwise_deg']}°, "
                  f"Rust {row['rust_clockwise_deg']}°")
    for t in (2, 5):
        active = [r["case"] for r in d["live"]
                  if float(r["elapsed_s"]) == t and r["display_frames"] == "true"]
        print(f"{t}초에도 프레임을 요청하는 조건 · " + ", ".join(active))


if __name__ == "__main__":
    main()


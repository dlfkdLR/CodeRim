"""Frozen build.py readers exercise production search, ranking and date formatting on Darwin."""

import argparse, datetime as dt, hashlib, json, os, subprocess as sp
from pathlib import Path


def generate():
    epoch = 978307200
    pts = [
        dt.datetime(2024, 3, 10, 10, tzinfo=dt.timezone.utc),
        dt.datetime(2024, 11, 3, 9, tzinfo=dt.timezone.utc),
        dt.datetime(2011, 12, 30, 10, tzinfo=dt.timezone.utc),
        dt.datetime(2025, 1, 1, tzinfo=dt.timezone.utc),
        dt.datetime(2019, 4, 30, 15, tzinfo=dt.timezone.utc),
        dt.datetime(2020, 2, 29, tzinfo=dt.timezone.utc),
    ]
    times = [
        p.timestamp() - epoch + d
        for p in pts
        for d in [
            -86401,
            -3600,
            -1,
            -0.000501,
            -0.000499,
            -0.0000002,
            0,
            0.0000002,
            0.0005,
            1,
            3600,
            86400,
        ]
    ] + [None]
    marks = [
        "Straße",
        "STRASSE",
        "é",
        "e\u0301",
        "Ⓐ",
        "Ａ",
        "가",
        "가",
        "🇰🇷",
        "İstanbul",
        "Istanbul",
        "ısı",
        "æ",
        "œ",
        "ff",
        "ﬁ",
        "ﬃ",
        "カタカナ",
        "ｶﾀｶﾅ",
        "Chat 02",
        "Chat 2",
        "☀️",
        "🪴",
        "خط",
        "Æ",
    ]
    rows = [
        {
            "id": marks[i % len(marks)] + "-" + str(i % 17),
            "title": ([None, "", marks[(i * 5) % len(marks)]][i % 3]),
            "time": times[i % len(times)],
            "tokens": (i * 13) % 17,
        }
        for i in range(291)
    ]
    queries = [
        "",
        " \t\n",
        "2024",
        "2020",
        "2025",
        "2019",
        "Dec",
        "31",
        "Nov",
        "3",
        "Mar",
        "30",
        "2024-03-10T10:00:00Z",
        "2024-03-10",
        " 12월 ",
        "令和",
        "01:00",
        "000",
        "NOT-NONEMPTY",
        "١٢",
        "févr.",
        "29",
        "12月",
        "\u200b",
        "0:00:00Z",
        *marks,
        *["가", "é", "g", "2", "   ", "1111"],
    ]
    return rows, queries


def run(p, arch, side, job, locale, zone):
    return sp.check_output(
        [
            p / (arch + "-" + side) / "driver",
            "-AppleLocale",
            locale,
            "-AppleLanguages",
            "(" + locale.split("_")[0] + ")",
        ],
        input=json.dumps(job, ensure_ascii=False).encode(),
        env={**os.environ, "TZ": zone},
    )


def check(args):
    p = args.directory
    rows, queries = generate()
    result = []
    for arch in ["arm64", "x86_64"]:
        for locale, zone in [
            ("en_US", "America/Los_Angeles"),
            ("ko_KR", "Asia/Seoul"),
            ("tr_TR", "Europe/Istanbul"),
            ("fr_FR", "Europe/Paris"),
            ("ja_JP@calendar=japanese", "Asia/Tokyo"),
            ("ar_SA@calendar=islamic-umalqura", "Asia/Riyadh"),
            ("en_US", "Pacific/Apia"),
        ]:
            for limit in [0, 5, 100]:
                job = {"rows": rows, "queries": queries, "limit": limit}
                ref = None
                for side in ["release", "previous", "candidate", "source"]:
                    raw = run(p, arch, side, job, locale, zone)
                    if ref is None:
                        ref = raw
                    elif ref != raw:
                        a, b = json.loads(ref), json.loads(raw)
                        out = [
                            (i, queries[i], x, y)
                            for i, (x, y) in enumerate(zip(a, b))
                            if x != y
                        ]
                        (p / "mismatch.json").write_text(
                            json.dumps(
                                {
                                    "arch": arch,
                                    "locale": locale,
                                    "zone": zone,
                                    "limit": limit,
                                    "side": side,
                                    "diffs": out,
                                },
                                ensure_ascii=False,
                            )
                        )
                        raise RuntimeError(
                            (
                                arch,
                                locale,
                                zone,
                                limit,
                                side,
                                [
                                    (
                                        y[0],
                                        y[1],
                                        y[2]["sourceCount"],
                                        y[3]["sourceCount"],
                                    )
                                    for y in out[:5]
                                ],
                            )
                        )
                result.append(
                    {
                        "arch": arch,
                        "locale": locale,
                        "timeZone": zone,
                        "limit": limit,
                        "queries": len(queries),
                        "digest": hashlib.sha256(ref).hexdigest(),
                    }
                )
    (p / "differential.json").write_text(json.dumps(result, indent=2) + "\n")


if __name__ == "__main__":
    a = argparse.ArgumentParser()
    a.add_argument("directory", type=Path)
    check(a.parse_args())

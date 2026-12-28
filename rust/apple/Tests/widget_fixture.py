"""Derive a display-only synthetic 30-day widget sample from the v1 baseline."""
import datetime
import json
from pathlib import Path
import sys


def build_fixture(target: Path) -> None:
    root = Path(__file__).resolve().parents[3]
    baseline = root / "rust/compat/baseline/macos/snapshot.json"
    fixture = json.loads(baseline.read_bytes())
    measured = fixture["generatedAt"]
    date = datetime.datetime.fromisoformat(measured.removesuffix("Z")).date()
    provider = fixture["providers"][0]
    limits = provider["limits"]
    limits["windows"].insert(0, {
        "id": "session", "name": "Session", "usedPercent": 32.0,
        "durationMinutes": 300, "resetsAt": "2026-01-15T13:30:00Z",
    })
    limits["windows"].append({
        "id": "credits", "name": "Balance", "displayValue": "24.50 USD",
    })
    days = []
    for offset in range(30):
        day = date - datetime.timedelta(days=29 - offset)
        tokens = 1_200 if day == date else (offset * 4_241 + 500) % 14_400
        days.append({
            "date": day.isoformat() + "T00:00:00Z", "tokens": tokens,
            "estimatedCostUSD": round(tokens / 10_000, 4), "costIsPartial": offset == 2,
        })
    provider["history"] = {
        "scope": "this-mac", "state": "ready", "updatedAt": measured,
        "timeZoneIdentifier": "UTC", "days": days, "costIsPartial": True,
        "estimatedCostUSD": sum(day["estimatedCostUSD"] for day in days),
        "totalTokens": sum(day["tokens"] for day in days),
    }
    target.write_text(json.dumps(fixture))


if __name__ == "__main__":
    build_fixture(Path(sys.argv[1]))

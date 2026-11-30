"""Synthetic snapshots for the published 10,000-entry ProviderCostUsage limit."""
import copy


def with_history(source, count, *, hidden=False, model_size=0):
    snapshot = copy.deepcopy(source)
    provider = snapshot["providers"][0]
    key = "cachedLimits" if hidden else "limits"
    if hidden:
        provider[key] = copy.deepcopy(provider["limits"])
    entries = [{"date": f"2024-02-{1 + i % 29:02}", "model": "x" * model_size + str(i),
                "inputTokens": i, "cost": i / 64} for i in range(count)]
    provider[key]["costUsage"] = {"currency": "USD", "historyDays": 30,
                                  "historyLabel": "Cost history fixture", "entries": entries}
    return snapshot

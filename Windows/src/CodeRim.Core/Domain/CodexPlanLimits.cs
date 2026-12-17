namespace CodeRim.Core.Domain;

/// <summary>Quota visibility from the live Codex plan, independent of its display label.</summary>
public static class CodexPlanLimits
{
    public const string ResetCreditsId = "rate-limit-reset-credits";

    // The server's reset-credit row never defines an allowance. Exclude it before
    // checking whether five-hour windows are the only quotas the account reports.
    public static IReadOnlyList<LimitWindow> MeteredWindows(IReadOnlyList<LimitWindow> windows, string? plan)
    {
        ArgumentNullException.ThrowIfNull(windows);
        if (windows.Any(window => window.Id == ResetCreditsId))
            windows = windows.Where(window => window.Id != ResetCreditsId).ToArray();
        return VisibleWindows(windows, plan);
    }

    public static IReadOnlyList<LimitWindow> VisibleWindows(IReadOnlyList<LimitWindow> windows, string? plan)
    {
        ArgumentNullException.ThrowIfNull(windows);
        if (!string.Equals(plan?.Trim(), "pro", StringComparison.OrdinalIgnoreCase)) return windows;
        var kept = windows.Where(window => window.DurationMinutes is < 270 or > 330).ToArray();
        // Keep the reported data if this is the account's only quota, as on Mac.
        return kept.Length == 0 ? windows : kept;
    }
}

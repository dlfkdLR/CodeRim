using System.Globalization;

namespace CodeRim.Core.Domain;

/// <summary>The notch's reserved/deficit metric, distinct from Account Limits' projection.</summary>
public sealed record NotchUsagePace(double PercentagePoints)
{
    public bool IsDeficit => PercentagePoints > 0;
    public string Summary
    {
        get
        {
            var magnitude = Math.Abs(PercentagePoints);
            if (magnitude <= 100)
            {
                int tenths = (int)Math.Round(magnitude * 10, MidpointRounding.AwayFromZero);
                if (tenths == 0 && magnitude > 0) return IsDeficit ? "<0.1% deficit" : "<0.1% reserved";
                // The largest projected magnitude is 100, with at most one decimal place.
                Span<char> digits = stackalloc char[5];
                (tenths / 10).TryFormat(digits, out var length, provider: CultureInfo.InvariantCulture);
                if (tenths % 10 != 0)
                {
                    digits[length++] = '.';
                    digits[length++] = (char)('0' + tenths % 10);
                }
                return string.Concat(digits[..length], IsDeficit ? "% deficit" : "% reserved");
            }
            var rounded = Math.Round(magnitude, 1, MidpointRounding.AwayFromZero);
            var value = rounded == 0 && magnitude > 0 ? "<0.1" : rounded.ToString("0.#", CultureInfo.InvariantCulture);
            return value + "% " + (IsDeficit ? "deficit" : "reserved");
        }
    }

    public static NotchUsagePace? For(LimitWindow window, DateTimeOffset now)
    {
        ArgumentNullException.ThrowIfNull(window);
        if (window.UsedPercent is not { } used || !double.IsFinite(used) || used < 0
            || window.DurationMinutes <= 0 || window.ResetsAt is not { } reset) return null;
        var remaining = (reset - now).TotalSeconds;
        if (remaining <= 0) return null;
        var usedFraction = used / 100;
        var duration = window.DurationMinutes * 60d;
#if CODERIM_RUST_ACCOUNTING
        if (RustNotchUsagePace.TryCalculate(usedFraction, duration, remaining, out var points)) return new(points);
#endif
        var elapsed = 1 - Math.Min(remaining / duration, 1);
        return new((Math.Min(usedFraction, 1) - elapsed) * 100);
    }
}

using CodeRim.Core.Domain;

namespace CodeRim.Core.Services;

public enum AnalyticsRange { Today, SevenDays, ThirtyDays }
public sealed record AnalyticsBucket(DateTimeOffset Start, DateTimeOffset End, TokenUsage Usage, CostSummary Cost);
public static class AnalyticsTimeline
{
    // A Date scale uses elapsed time, including partial final intervals and DST.
    // Swift Charts centers the single value of a zero-length midnight domain.
    public static double Position(DateTimeOffset value, DateTimeOffset start, DateTimeOffset through, double width) =>
        through <= start ? width / 2 : width * Math.Clamp((double)(value - start).Ticks / (through - start).Ticks, 0, 1);

    // Swift Charts resolves a raw selected date to the closest bucket start.
    // Keep the earlier bucket for an exact tie and preserve the raw date in the view.
    public static AnalyticsBucket? Nearest(IReadOnlyList<AnalyticsBucket> buckets, DateTimeOffset selected)
    {
        AnalyticsBucket? nearest = null;
        var distance = long.MaxValue;
        foreach (var bucket in buckets)
        {
            var candidate = Math.Abs((bucket.Start - selected).Ticks);
            if (candidate >= distance) continue;
            nearest = bucket; distance = candidate;
        }
        return nearest;
    }
    public static DateTimeOffset Start(AnalyticsRange range, DateTimeOffset now, TimeZoneInfo zone)
    {
        var days = range switch { AnalyticsRange.SevenDays => 6, AnalyticsRange.ThirtyDays => 29, _ => 0 };
        return UsageCalendar.LocalMidnight(TimeZoneInfo.ConvertTime(now, zone).Date.AddDays(-days), zone);
    }
    public static IReadOnlyList<AnalyticsBucket> Build(IEnumerable<UsageEvent> source, AnalyticsRange range,
        DateTimeOffset now, TimeZoneInfo zone)
    {
        var start = Start(range, now, zone);
        // SQLite supplies time-ordered events. Materialize once, and use a stable sort only
        // when needed so equal timestamps retain the original order for saturating sums.
        var events = source.Where(e => e.OccurredAt >= start && e.OccurredAt <= now).ToArray();
        for (var i = 1; i < events.Length; i++)
        {
            if (events[i].OccurredAt >= events[i - 1].OccurredAt) continue;
            events = events.OrderBy(e => e.OccurredAt).ToArray();
            break;
        }
        UsageAnalytics.MissingCostExports missing = default;
        var excluded = UsageAnalytics.Estimate(events, ref missing).ExcludedModels;
        var excludedModels = excluded.Count == 0 ? null : excluded.ToHashSet(StringComparer.Ordinal);
        var output = new List<AnalyticsBucket>(); var index = 0;
        for (var cursor = start; cursor <= now;)
        {
            var next = range == AnalyticsRange.Today ? cursor.AddHours(1)
                : UsageCalendar.LocalMidnight(TimeZoneInfo.ConvertTime(cursor, zone).Date.AddDays(1), zone);
            var end = next <= now ? next : now == DateTimeOffset.MaxValue ? now : now.AddTicks(1);
            var first = index;
            while (index < events.Length && events[index].OccurredAt < end) index++;
            var cost = UsageAnalytics.EstimateBucket(events.AsSpan(first, index - first), excludedModels, ref missing, out var usage);
            output.Add(new(cursor, end, usage, cost));
            if (next <= cursor || next > now) break;
            cursor = next;
        }
        return output;
    }
}

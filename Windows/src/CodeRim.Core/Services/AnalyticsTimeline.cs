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
        var filtered = source.Where(e => e.OccurredAt >= start && e.OccurredAt <= now);
#if CODERIM_RUST_ACCOUNTING
        if (source is UsageEvent[] { Length: >= 512 and <= 1_000_000 })
        {
            // Snapshot caller-owned references once. SQLite returns them in time order;
            // keep equal-time events in their original order on other sources as well.
            var selected = filtered.ToArray();
            if (selected.Length >= 512)
            {
                for (int i = 1; i < selected.Length; i++)
                {
                    if (selected[i].OccurredAt >= selected[i - 1].OccurredAt) continue;
                    selected = selected.OrderBy(e => e.OccurredAt).ToArray();
                    break;
                }
                return BuildBuckets(selected, range, start, now, zone, useNativeBuckets: true);
            }
            filtered = selected;
        }
#endif
        var events = filtered.OrderBy(e => e.OccurredAt).ToArray();
        return BuildBuckets(events, range, start, now, zone, useNativeBuckets: false);
    }

    private static List<AnalyticsBucket> BuildBuckets(UsageEvent[] events, AnalyticsRange range,
        DateTimeOffset start, DateTimeOffset now, TimeZoneInfo zone, bool useNativeBuckets)
    {
        var excludedModels = UsageAnalytics.Estimate(events).ExcludedModels.ToHashSet(StringComparer.Ordinal);
        var output = new List<AnalyticsBucket>(); var index = 0;
        for (var cursor = start; cursor <= now;)
        {
            var next = range == AnalyticsRange.Today ? cursor.AddHours(1)
                : UsageCalendar.LocalMidnight(TimeZoneInfo.ConvertTime(cursor, zone).Date.AddDays(1), zone);
            var end = next <= now ? next : now == DateTimeOffset.MaxValue ? now : now.AddTicks(1);
#if CODERIM_RUST_ACCOUNTING
            if (useNativeBuckets)
            {
                int first = index;
                while (index < events.Length && events[index].OccurredAt < end) index++;
                var cost = UsageAnalytics.EstimateBucket(events.AsSpan(first, index - first), excludedModels, out var usage);
                output.Add(new(cursor, end, usage, cost));
            }
            else
#endif
            {
                var rows = new List<UsageEvent>();
                while (index < events.Length && events[index].OccurredAt < end) rows.Add(events[index++]);
                var usage = rows.Aggregate(TokenUsage.Zero, (sum, e) => sum.Add(e.Usage));
                output.Add(new(cursor, end, usage, UsageAnalytics.Estimate(rows, excludedModels)));
            }
            if (next <= cursor || next > now) break;
            cursor = next;
        }
        return output;
    }
}

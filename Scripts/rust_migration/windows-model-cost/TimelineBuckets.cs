using System.Diagnostics;
using System.Security.Cryptography;
using System.Text.Json;
using CodeRim.Core.Domain;
using CodeRim.Core.Services;

internal static class TimelineBuckets
{
    private static readonly DateTimeOffset Anchor = new(2026, 11, 1, 20, 0, 0, TimeSpan.Zero);
    private static readonly string[] Models = ["gpt-5.6", "gpt-5.6-sol", "gpt-4o", "e\u0301", "é", "unknown\0model"];

    private static UsageEvent[] Events(DateTimeOffset through, int count, int variant)
    {
        var events = new UsageEvent[count];
        for (int i = 0; i < count; i++)
        {
            // Include the previous month, the end of the last bucket and equal instants.
            long offset = i < count - 4
                ? -(count - 5 - i) / 3 * (26L * TimeSpan.TicksPerDay / count)
                : i - (count - 3);
            string name = variant == 3 ? "model-" + i : Models[i % Models.Length];
            var tokens = new TokenUsage(i % 5 == 0 ? 300_001 : 100, i % 17, i % 33, i % 7 == 3 ? null : 2);
            if (variant == 2 && i % 8 <= 2) tokens = (i % 8) switch {
                0 => new(long.MaxValue, 0, long.MaxValue, 0), 1 => new(1, 2, -4, null), _ => new(long.MinValue, -4, -7, -1)
            };
            if (variant == 4 && i % 67 == 0) name = null!;
            if (variant == 5 && i % 97 == 0) { name = null!; tokens = TokenUsage.Zero; }
            var instant = through.AddTicks(offset).ToOffset(TimeSpan.FromMinutes(i % 2 == 0 ? 345 : -210));
            events[i] = new UsageEvent("id" + i, instant, tokens, name, "project", "session", "codex", "project")
                { PricingContext = (i % 5) switch { 0 => null, 1 => PricingContext.Standard, 2 => PricingContext.HighContext, 3 => (PricingContext)7, _ => PricingContext.Standard } };
        }
        if (variant == 1) Array.Reverse(events);
        return events;
    }

    private static string Describe(IEnumerable<UsageEvent> source, AnalyticsRange range, DateTimeOffset through, TimeZoneInfo zone)
    {
        try
        {
            var bins = AnalyticsTimeline.Build(source, range, through, zone);
            var encoded = bins.Select(b => new { start = b.Start.UtcTicks, startOffset = b.Start.Offset.Ticks,
                end = b.End.UtcTicks, endOffset = b.End.Offset.Ticks, b.Usage, cost = b.Cost.Amount is decimal c ? decimal.GetBits(c) : null,
                b.Cost.ExcludedTokens, b.Cost.ExcludedModels, b.Cost.IsPartial, b.Cost.Label });
            var storage = JsonSerializer.SerializeToUtf8Bytes(encoded);
            var nearest = AnalyticsTimeline.Nearest(bins, through.AddTicks(through.UtcTicks == DateTimeOffset.MaxValue.UtcTicks ? -1 : 1));
            return $"{bins.GetType().Name}/{bins.Count}/{nearest?.Start.UtcTicks}/{Convert.ToHexString(SHA256.HashData(storage))}";
        }
        catch (Exception e) when (e is ArgumentException or OverflowException or NullReferenceException)
        {
            return $"{e.GetType().FullName}/{e.Message}";
        }
    }

    internal static object States(string database)
    {
        var results = new SortedDictionary<string, string>(StringComparer.Ordinal);
        var zones = new[] { TimeZoneInfo.Utc, TimeZoneInfo.FindSystemTimeZoneById("America/New_York"),
            TimeZoneInfo.FindSystemTimeZoneById("Australia/Lord_Howe"), TimeZoneInfo.FindSystemTimeZoneById("Asia/Kathmandu") };
        foreach (var range in Enum.GetValues<AnalyticsRange>())
        foreach (var through in new[] { Anchor, Anchor.AddDays(-238), Anchor.AddHours(-16), Anchor.AddDays(-6000) })
        foreach (var zone in zones)
        foreach (int n in new[] { 1, 511, 512, 513, 615 })
        {
            var input = Events(through, n, n % 3);
            results[$"{range}/{through.UtcTicks}/{zone.Id}/{n}"] = Describe(input, range, through, zone);
        }
        for (int variant = 0; variant <= 5; variant++)
        {
            var input = Events(Anchor, variant == 3 ? 19_000 : 1921, variant);
            foreach (var range in Enum.GetValues<AnalyticsRange>())
                results[$"edge/{variant}/{range}"] = Describe(input, range, Anchor, TimeZoneInfo.Utc);
        }
        var large = Events(Anchor, 4096, 0);
        var ledger = new UsageRepository(database);
        var restored = ledger.Rebuild("codex", large).ToArray();
        results["sqlite"] = Describe(restored, AnalyticsRange.ThirtyDays, Anchor, TimeZoneInfo.Utc);
        results["enumerator"] = Describe(restored.Where(e => e.PricingContext is not null), AnalyticsRange.SevenDays, Anchor, TimeZoneInfo.Utc);
        foreach (var through in new[] { DateTimeOffset.MinValue, DateTimeOffset.MaxValue })
        foreach (var range in Enum.GetValues<AnalyticsRange>())
            results[$"limit/{through.UtcTicks}/{range}"] = Describe(large, range, through, TimeZoneInfo.Utc);
        return results;
    }

    internal static object Cost()
    {
        var output = new List<object>();
        foreach (int size in new[] { 128, 4096, 16_384 })
        {
            var input = Events(Anchor, size, 0);
            var samples = new List<object>();
            for (int sample = 0; sample < 9; sample++)
            {
                const int repeats = 10;
                var clock = Stopwatch.GetTimestamp();
                long allocated = GC.GetAllocatedBytesForCurrentThread();
                IReadOnlyList<AnalyticsBucket>? bins = null;
                for (int i = 0; i < repeats; i++) bins = AnalyticsTimeline.Build(input, AnalyticsRange.ThirtyDays, Anchor, TimeZoneInfo.Utc);
                long bytes = (GC.GetAllocatedBytesForCurrentThread() - allocated) / repeats;
                double elapsedUs = Stopwatch.GetElapsedTime(clock).TotalMicroseconds / repeats;
                if (sample > 1) samples.Add(new { elapsedUs, bytes, count = bins!.Count });
            }
            output.Add(new { size, samples });
        }
        return output;
    }
}

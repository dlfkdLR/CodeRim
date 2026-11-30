using CodeRim.Core.Domain;
using CodeRim.Core.Services;
using Microsoft.Data.Sqlite;

internal static class EventUpsertContract
{
    internal static object Run(string[] args)
    {
        var repo = new UsageRepository(args[0]);
        var provider = args[2];
        var mode = args[3];
        var source = args[4];
        int size = int.Parse(args[5], System.Globalization.CultureInfo.InvariantCulture);
        var epoch = DateTimeOffset.UnixEpoch;
        string[] names = ["", "é", "e\u0301", "값\0🪐", "half\ud801", "\udcffend", "a", "A", new string('x', 1024)];
        var events = Enumerable.Range(0, size).Select(i => new UsageEvent(
            i == 0 ? "restored" : i == 1 ? "blocked" : $"id-{i % 13}-{names[i % names.Length]}",
            epoch.AddTicks(i % 8 == 0 ? -1 : 9_999 + i * 10_000),
            (i % 7) switch
            {
                0 => new(-7, 3, -1, -6), 1 => new(long.MaxValue, long.MaxValue - 2, i, 2),
                2 => new(100 + i, 7, 19), _ => new(100 + i, i % 5, i, i % 11),
            },
            names[i % 9], names[(i + 1) % 9], names[(i + 2) % 9],
            i % 11 == 9 ? "unrelated" : provider, names[(i + 3) % 9])
        {
            ImportParentSessionId = i % 3 == 0 ? names[(i + 4) % 9] : null,
            PricingContext = (PricingContext)(i % 4 - 1), Repaired = i % 17 == 4,
        }).ToArray();
        // Include the restored row regardless of the pre-epoch cutoff.
        if (size > 0) events[0] = events[0] with { OccurredAt = epoch.AddSeconds(10) };
        if (mode.StartsWith("missing-", StringComparison.Ordinal))
        {
            var original = events[5];
            events[5] = mode[8..] switch
            {
                "id" => original with { EventKey = null! }, "model" => original with { Model = null! },
                "project" => original with { Project = null! }, "projectId" => original with { ProjectId = null! },
                "session" => original with { SessionId = null! }, "row" => null!, _ => throw new ArgumentException(mode),
            };
        }
        var visited = new List<int>();
        IEnumerable<UsageEvent> Stream()
        {
            for (var i = 0; i < events.Length; i++)
            {
                visited.Add(i);
                if (mode == "throw" && i == 17) throw new InvalidOperationException("fixture enumerator");
                yield return events[i];
            }
        }
        IEnumerable<UsageEvent> rows = source switch { "array" => events, "list" => events.ToList(), _ => Stream() };
        try
        {
            var stored = mode == "rebuild" ? repo.Rebuild(provider, rows) : repo.Merge(provider, rows);
            return new { rows = stored.Count, sessions = repo.ReadSessionDetails(provider).Count, repo.LastWriteRepairedEvents,
                partial = repo.HasRepairedEventsSince(provider, epoch.AddDays(-1)), visited };
        }
        catch (Exception e) when (e is not OutOfMemoryException)
        {
            var sql = e as SqliteException;
            return new { type = e.GetType().Name, e.Message, code = sql?.SqliteErrorCode, extended = sql?.SqliteExtendedErrorCode, visited };
        }
    }
}

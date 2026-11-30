using System.Diagnostics;
using System.Security.Cryptography;
using System.Text.Json;
using CodeRim.Core.Domain;
using CodeRim.Core.Services;

if (args.Contains("--after-history", StringComparer.Ordinal))
{
    var epoch = DateTimeOffset.UnixEpoch;
    var seed = new UsageEvent("fixture", epoch, new(10, 2, 1), "model", "project", "session", "codex", "project");
    _ = UsageAggregation.Aggregate([seed], epoch, WeekStart.Monday, false, TimeZoneInfo.Utc);
}

foreach (var line in File.ReadLines(args[2]))
{
    var request = JsonSerializer.Deserialize<Request>(line)!;
    var sessions = request.Ids.Select((id, index) => new SessionActivity("entry-" + index,
        "codex", "Unchanged", "waiting", DateTimeOffset.UnixEpoch) { CodexThreadId = id, Detail = "live" }).ToArray();
    for (int repetition = 0; repetition < 5; repetition++)
    {
        long before = GC.GetAllocatedBytesForCurrentThread();
        long start = Stopwatch.GetTimestamp();
        IReadOnlyList<SessionActivity> result = sessions;
        string? error = null;
        try
        {
            result = CodexActivityCatalogue.Enrich(sessions, args[0], args[1], new CancellationToken(request.Canceled));
        }
        catch (OperationCanceledException ex)
        {
            error = ex.GetType().Name;
        }
        double elapsedUs = Stopwatch.GetElapsedTime(start).TotalMicroseconds;
        long allocated = GC.GetAllocatedBytesForCurrentThread() - before;
        var payload = JsonSerializer.SerializeToUtf8Bytes(result);
        Console.WriteLine(JsonSerializer.Serialize(new
        {
            request.Name, repetition, error, elapsedUs, allocated,
            loaded = AppContext.GetData("CodeRim.UsageCore.RustAccountingLibrary.Loaded") is true,
            matched = result.Count(row => row.Detail != "live"),
            parents = result.Count(row => row.ParentThreadId != null),
            digest = Convert.ToHexString(SHA256.HashData(payload))
        }));
    }
}
record Request(string Name, string[] Ids, bool Canceled = false);

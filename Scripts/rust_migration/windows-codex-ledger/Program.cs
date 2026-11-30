using System.Diagnostics;
using System.Security.Cryptography;
using System.Text.Json;
using CodeRim.Core.Domain;
using CodeRim.Core.Services;

// Query an explicitly supplied fixture directory. An optional second argument
// persists the resulting events and session metadata in the supplied SQLite file.
var options = new JsonSerializerOptions { PropertyNamingPolicy = JsonNamingPolicy.CamelCase };
string Hash(object value) => Convert.ToHexString(SHA256.HashData(JsonSerializer.SerializeToUtf8Bytes(value, options)));
object Fields(UsageEvent item) => new {
    item.EventKey, ticks = item.OccurredAt.Ticks, offset = item.OccurredAt.Offset.Ticks,
    item.Usage, item.Model, item.Project, item.SessionId, item.Provider, item.ProjectId, item.Repaired, item.PricingContext
};
var root = Path.GetFullPath(args[0]);
UsageRepository? database = args.Length > 1 ? new UsageRepository(args[1]) : null;
using var process = Process.GetCurrentProcess();
while (Console.ReadLine() is { } line)
{
    var query = JsonSerializer.Deserialize<Query>(line, options)!;
    if (Path.GetFileName(query.Name) != query.Name) throw new ArgumentException("Expected a fixture file name.");
    string path = Path.Combine(root, query.Name);
    long budget = query.Budget < 0 ? new FileInfo(path).Length : query.Budget;
    long begin = Stopwatch.GetTimestamp(), allocated = GC.GetAllocatedBytesForCurrentThread();
    var cpuStart = process.TotalProcessorTime;
    UsageSourceReadResult? result = null;
    int checks = 0;
    for (int i = 0; i < query.Times; i++)
    {
        result = UsageSourceReader.Read(path, query.Limit, budget, "codex", new byte[32], query.Strict, CancellationToken.None);
        checks += result.Events.Count;
    }
    if (result is null) throw new ArgumentException("The requested repetition count must be positive.");
    var micros = Stopwatch.GetElapsedTime(begin).TotalMicroseconds;
    var allocations = GC.GetAllocatedBytesForCurrentThread() - allocated;
    var cpu = (process.TotalProcessorTime - cpuStart).TotalMicroseconds;
    string? sql = null, err = null;
    if (database is not null)
    {
        try { database.Merge("codex", result.Events, result.Details is null ? null : [result.Details]); }
        catch (Exception ex) { err = ex.GetType().Name; }
        sql = Hash(database.Read("codex").Select(Fields));
    }
    Console.WriteLine(JsonSerializer.Serialize(new {
        hash = Hash(result.Events.Select(Fields)), result.Details, result.ResourceLimitReached, result.UncountedUsage,
        result.Partial, checks, standard = result.Events.Count(e => e.PricingContext == PricingContext.Standard),
        high = result.Events.Count(e => e.PricingContext == PricingContext.HighContext),
        unknown = result.Events.Count(e => e.PricingContext == null), corrected = result.Events.Count(e => e.Repaired),
        withWrites = result.Events.Count(e => e.Usage.CacheWriteInputTokens.HasValue),
        prefix = result.PrefixHash is null ? null : Convert.ToHexString(result.PrefixHash), sql, err, micros, allocations, cpu
    }, options));
}

internal sealed record Query(string Name, bool Strict, int Limit, long Budget, int Times);

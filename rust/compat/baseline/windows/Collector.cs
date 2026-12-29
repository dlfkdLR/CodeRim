// Benchmark adapter for the unmodified 2.1.41 scan, merge and aggregation.
// Its two inputs follow the shared Swift/Rust collector fixture contract.
using System.Diagnostics;
using System.Text.Json;
using CodeRim.Core.Domain;
using CodeRim.Core.Services;

if (args.Length != 2 || !Path.IsPathFullyQualified(args[0]) || Directory.Exists(args[0])
    || !int.TryParse(args[1], out var count) || count is not (10_000 or 100_000))
    throw new ArgumentException("Expected a fresh absolute sample directory and 10000 or 100000.");

var root = Directory.CreateDirectory(args[0]);
var inputs = root.Parent!.FullName;
var log = Path.Combine(root.FullName, "stress.jsonl");
File.Copy(Path.Combine(inputs, "codex", "stress.jsonl"), log);
var repository = new UsageRepository(Path.Combine(root.FullName, "usage.sqlite"));
var key = Enumerable.Range(0, 32).Select(i => (byte)i).ToArray();
var scanner = new UsageScanner("codex", [root.FullName], key);
var now = DateTimeOffset.FromUnixTimeSeconds(1768478400);
var metrics = new Dictionary<string, object>();
string? storedVersion = null;
IReadOnlyList<UsageEvent> retained = [];
foreach (var stage in new[] { "initial", "replay", "append" })
{
    if (stage == "append")
    {
        using var append = new FileStream(log, FileMode.Append);
        append.Write(File.ReadAllBytes(Path.Combine(inputs, "append")));
    }
    var timer = Stopwatch.StartNew();
    var scan = scanner.Scan(WeekStart.Monday, now);
    var changed = scan.ContentVersion != storedVersion;
    if (changed)
    {
        retained = repository.Merge("codex", scan.Events, scan.Sessions);
        storedVersion = scan.ContentVersion;
    }
    var snapshot = UsageAggregation.Aggregate(retained, now, WeekStart.Monday, false, TimeZoneInfo.Utc);
    timer.Stop();
    var n = count + (stage == "append" ? 1 : 0);
    if (changed != (stage != "replay") || scan.SourceCount != 1 || scan.HasMoreWork
        || scan.Events.Count != n || retained.Count != n || scan.Snapshot.Quality != DataQuality.Exact
        || scan.Snapshot.AllTime != snapshot.AllTime)
        throw new InvalidDataException("The scan, merge, or content cache did not match the fixture.");
    foreach (var total in new[] { snapshot.Today, snapshot.Week, snapshot.Month, snapshot.AllTime })
        if (total.InputTokens != n || total.CachedInputTokens != n / 2 || total.OutputTokens != n / 4)
            throw new InvalidDataException("A 2.1.41 period has incorrect token totals.");
    metrics[$"{stage}_seconds"] = timer.Elapsed.TotalSeconds;
    // The sole source is immutable during a scan. In 2.1.41 a changed source
    // is parsed completely. The prefix verification pass requires a concurrent write.
    metrics[$"{stage}_processed_bytes"] = changed ? new FileInfo(log).Length : 0;
    metrics[$"{stage}_fingerprint_bytes"] = 0;
}
Console.WriteLine(JsonSerializer.Serialize(metrics));

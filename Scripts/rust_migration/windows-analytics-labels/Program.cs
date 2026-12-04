// Runs the same read-only metadata entry point as DashboardStore's retained-history refresh.
using System.Diagnostics;
using System.Security.Cryptography;
using System.Text.Json;
using CodeRim.Core.Services;
using CodeRim.Core.Domain;

var query = JsonSerializer.Deserialize<Query>(File.ReadAllText(args[0]))!;
if (query.ScanRoot is { } sources)
{
    var scan = new UsageScanner("codex", [sources], new byte[32]).Scan(WeekStart.Monday, DateTimeOffset.UtcNow);
    if (scan.Events.Count != 1) throw new InvalidDataException("Retained usage did not load the fixture event.");
}
const string loadMarker = "CodeRim.UsageCore.RustAccountingLibrary.Loaded";
var bridgeBefore = AppContext.GetData(loadMarker) is true;
var samples = new List<object>();
byte[]? output = null;
string? error = null;
var labels = 0;
double previousUs = 0;
for (var i = 0; i < query.Runs; i++)
{
    var token = new CancellationToken(query.Cancel);
    var before = GC.GetAllocatedBytesForCurrentThread();
    var start = Stopwatch.GetTimestamp();
    try
    {
        var found = CodexActivityCatalogue.ReadAnalyticsLabels(query.Keys, query.State, query.Desktop, token);
        var elapsedUs = Stopwatch.GetElapsedTime(start).TotalMicroseconds;
        var allocated = GC.GetAllocatedBytesForCurrentThread() - before;
        var bytes = JsonSerializer.SerializeToUtf8Bytes(found.Select(pair => new[] { pair.Key, pair.Value.SessionTitle, pair.Value.ProjectName }));
        if (output is not null && !bytes.AsSpan().SequenceEqual(output))
        {
            throw new InvalidDataException(
                $"Lookup {i + 1}/{query.Runs} changed ordered labels across identical calls " +
                $"for {query.Keys.Length} requested keys (preloaded: {query.ScanRoot is not null}). " +
                $"Previous: {labels} rows in {previousUs:F0} us, SHA256 {Convert.ToHexString(SHA256.HashData(output))}. " +
                $"Current: {found.Count} rows in {elapsedUs:F0} us, SHA256 {Convert.ToHexString(SHA256.HashData(bytes))}.");
        }
        previousUs = elapsedUs;
        output = bytes;
        labels = found.Count;
        samples.Add(new { elapsedUs, allocated });
    }
    catch (OperationCanceledException) when (query.Cancel) { error = "cancelled"; }
}
Console.WriteLine(JsonSerializer.Serialize(new { samples, count = labels, error, bridgeBefore, bridgeAfter = AppContext.GetData(loadMarker) is true,
    digest = output is null ? null : Convert.ToHexString(SHA256.HashData(output)),
    rows = output is not null && query.IncludeRows ? JsonDocument.Parse(output).RootElement : (JsonElement?)null }));
internal sealed record Query(string State, string? Desktop, string[] Keys, int Runs, bool Cancel, bool IncludeRows, string? ScanRoot);

using System.Collections;
using System.Diagnostics;
using System.Reflection;
using System.Text.Json;
using CodeRim.Core.Domain;
using CodeRim.Core.Services;

if (args.Contains("--after-history", StringComparer.Ordinal))
{
    var epoch = DateTimeOffset.UnixEpoch;
    var seed = new UsageEvent("fixture", epoch, new(10, 2, 1), "model", "project", "session", "codex", "project");
    _ = UsageAggregation.Aggregate([seed], epoch, WeekStart.Monday, false, TimeZoneInfo.Utc);
}

var titles = new ClaudeTranscriptTitles();
var cache = typeof(ClaudeTranscriptTitles).GetField("scans", BindingFlags.Instance | BindingFlags.NonPublic)!;
string? line;
while ((line = Console.ReadLine()) is not null)
{
    var request = JsonSerializer.Deserialize<Read>(line)!;
    if (request.New) titles = new ClaudeTranscriptTitles();
    long before = GC.GetAllocatedBytesForCurrentThread();
    var start = Stopwatch.GetTimestamp();
    string? title = null, error = null;
    try { title = titles.Title(request.Path); }
    catch (Exception ex) { error = ex.GetType().FullName; }
    var elapsed = Stopwatch.GetElapsedTime(start).TotalMicroseconds;
    var bytes = GC.GetAllocatedBytesForCurrentThread() - before;
    var scans = (IDictionary)cache.GetValue(titles)!;
    var state = scans[request.Path];
    var offset = (long?)state?.GetType().GetField("ReadOffset")?.GetValue(state);
    Console.WriteLine(JsonSerializer.Serialize(new { title, error, offset, count = scans.Count, elapsed, bytes,
        loaded = AppContext.GetData("CodeRim.UsageCore.RustAccountingLibrary.Loaded") is true }));
}
record Read(string Path, bool New = false);

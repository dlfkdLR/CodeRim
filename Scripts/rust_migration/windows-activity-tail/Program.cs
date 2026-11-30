using System.Diagnostics;
using System.Text.Json;
using CodeRim.Core.Services;

var input = JsonSerializer.Deserialize<Scenario[]>(File.ReadAllBytes(args[0]))!;
var directory = Path.GetFullPath(args[1]);
Directory.CreateDirectory(directory);
var now = DateTimeOffset.Parse("2024-09-16T12:34:56+00:00", System.Globalization.CultureInfo.InvariantCulture);
var observations = new List<object>();
foreach (var scenario in input)
{
    var path = Path.Combine(directory, scenario.Name + "-04e3ff11-82da-4cfe-9438-126207cd8b7e.jsonl");
    foreach (var step in scenario.Steps)
    {
        var bytes = Convert.FromBase64String(step.Data);
        using (var stream = new FileStream(path, step.Append ? FileMode.Append : FileMode.Create, FileAccess.Write))
        {
            for (var i = 0; i < step.Repeat; i++) stream.Write(bytes);
        }
        File.SetLastWriteTimeUtc(path, now.UtcDateTime.AddSeconds(step.AgeSeconds));
        var nativeBefore = NativeLoaded();
        var before = GC.GetAllocatedBytesForCurrentThread();
        var start = Stopwatch.GetTimestamp();
        try
        {
            var token = new CancellationToken(step.Cancel);
            var a = scenario.Claude ? ActivityReader.ReadClaude(path, now, token) : ActivityReader.ReadCodex(path, now, token);
            var ns = Stopwatch.GetElapsedTime(start).TotalNanoseconds;
            var allocated = GC.GetAllocatedBytesForCurrentThread() - before;
            observations.Add(new { scenario.Name, step.Label, a?.Id, a?.Provider, display = a?.Name, a?.State,
                ticks = a?.Since.UtcTicks, offset = a?.Since.Offset.Ticks, a?.CodexThreadId, a?.UsageSessionId,
                error = (string?)null, ns, allocated, nativeBefore, nativeAfter = NativeLoaded() });
        }
        catch (Exception ex) when (ex is OperationCanceledException or InvalidOperationException)
        {
            observations.Add(new { scenario.Name, step.Label, error = ex.GetType().FullName });
        }
    }
    File.Delete(path);
}
Console.WriteLine(JsonSerializer.Serialize(observations));

static bool NativeLoaded() => AppContext.GetData("CodeRim.UsageCore.RustAccountingLibrary.Loaded") is true;

internal sealed record Scenario(string Name, bool Claude, Step[] Steps);
internal sealed record Step(string Label, bool Append, string Data, int Repeat, int AgeSeconds, bool Cancel);

using System.Diagnostics;
using System.Text.Json;
using CodeRim.Core.Services;

if (args is ["--source-context", var contextPath])
{
    SourceContextProbe.Run(contextPath);
    return;
}
if (args is ["--source-context-import", var contextRoot, var contextDatabase])
{
    await SourceContextProbe.Import(contextRoot, contextDatabase);
    return;
}
if (args is ["--event-keys"])
{
    EventKeyProbe.Run();
    return;
}
if (args is ["--event-key-import", var scanRoot, var database])
{
    await EventKeyProbe.Import(scanRoot, database);
    return;
}
if (args is ["--headers", var query])
{
    HeaderParsingProbe.Run(query);
    return;
}
if (args is ["--fingerprint", var directory])
{
    var warmup = Path.Combine(directory, "fingerprint-warmup.jsonl");
    File.WriteAllText(warmup, new string(' ', 8192) + "\n{\"type\":\"assistant\",\"timestamp\":\"2026-11-20T01:00:00Z\",\"message\":{\"stop_reason\":\"tool_use\"}}\n");
    try { _ = ActivityReader.ReadClaude(warmup, DateTimeOffset.UtcNow); }
    finally { File.Delete(warmup); }
    FingerprintProbe.Run(directory);
    return;
}
var job = JsonSerializer.Deserialize<Query>(File.ReadAllText(args[0]))!;
if (job.Load)
{
    var path = Path.Combine(job.Directory, "load.jsonl");
    var read = ActivityReader.ReadClaude(path, DateTimeOffset.UtcNow);
    if (read?.State != "busy") throw new InvalidDataException("The native reader could not load the known turn.");
}
var rows = job.Lines.Select(Convert.FromBase64String).ToArray();
var states = new List<object>();
var samples = new List<object>();
for (int pass = 0; pass < job.Passes; pass++)
{
    var before = GC.GetAllocatedBytesForCurrentThread();
    var start = Stopwatch.GetTimestamp();
    int used = 0;
    for (int index = 0; index < rows.Length; index++)
        for (int provider = 0; provider < 2; provider++)
        {
            bool running = false;
            DateTimeOffset time = default;
            try
            {
                bool accepted = provider == 0
                    ? ActivityReader.TryClaude(rows[index], out running, out time)
                    : ActivityReader.TryCodex(rows[index], out running, out time);
                if (accepted) used++;
                if (pass == 0) states.Add(new { accepted, running, ticks = time.Ticks, offset = time.Offset.Ticks });
            }
            catch (Exception error) { if (pass == 0) states.Add(new { error = error.GetType().Name, running, ticks = time.Ticks, offset = time.Offset.Ticks }); }
        }
    samples.Add(new { elapsedUs = Stopwatch.GetElapsedTime(start).TotalMicroseconds,
        bytes = GC.GetAllocatedBytesForCurrentThread() - before, used });
}
var fileStates = new List<object>();
foreach (var step in job.FileSteps)
{
    var path = Path.Combine(job.Directory, step.Name ?? ("retained-" + step.Provider + ".jsonl"));
    var body = Convert.FromBase64String(step.Data);
    if (step.Action == "write") File.WriteAllBytes(path,body);
    if (step.Action == "append") { using var f = new FileStream(path, FileMode.Append); f.Write(body); }
    if (step.Action == "delete") File.Delete(path);
    if (File.Exists(path)) File.SetLastWriteTimeUtc(path,job.Now.UtcDateTime);
    var token = new CancellationToken(step.Action == "cancel");
    try
    {
        var result = step.Provider == "claude" ? ActivityReader.ReadClaude(path, job.Now, token) : ActivityReader.ReadCodex(path, job.Now, token);
        fileStates.Add(new { result?.State, ticks = result?.Since.Ticks, offset = result?.Since.Offset.Ticks, result?.CodexThreadId, result?.UsageSessionId, uri = result?.CodexThreadUri?.AbsoluteUri });
    }
    catch (Exception e) { fileStates.Add(new { error = e.GetType().Name }); }
}
var fileCosts = new List<object>();
foreach (var scenario in job.Benchmarks ?? [])
{
    var path = Path.Combine(job.Directory,scenario.Provider+"-"+scenario.Bytes+".jsonl");
    var fixture = Convert.FromBase64String(scenario.Data);
    var append = Convert.FromBase64String(scenario.Append);
    File.WriteAllBytes(path,fixture);
    for (int sample = 0; sample < 10; sample++)
    {
        if (sample >= 5)
        {
            using var writer = new FileStream(path,FileMode.Append);
            writer.Write(append);
        }
        var before = GC.GetAllocatedBytesForCurrentThread();
        var start = Stopwatch.GetTimestamp();
        var result = scenario.Provider == "claude" ? ActivityReader.ReadClaude(path,job.Now) : ActivityReader.ReadCodex(path,job.Now);
        var elapsedUs = Stopwatch.GetElapsedTime(start).TotalMicroseconds;
        var allocated = GC.GetAllocatedBytesForCurrentThread()-before;
        if (result is null) throw new InvalidDataException("The real monitor lost the current turn.");
        fileCosts.Add(new { scenario.Provider, scenario.Bytes, mode=sample==0?"first":sample<5?"unchanged":"append",
            elapsedUs, allocated, result.State, ticks=result.Since.Ticks, offset=result.Since.Offset.Ticks });
    }
}
Console.WriteLine(JsonSerializer.Serialize(new { states, fileStates, samples, fileCosts, loaded = AppContext.GetData("CodeRim.UsageCore.RustAccountingLibrary.Loaded") is true }));
internal sealed record Query(string Directory, bool Load, string[] Lines, int Passes, DateTimeOffset Now, Step[] FileSteps, Scenario[]? Benchmarks);
internal sealed record Step(string Provider, string Action, string Data, string? Name);
internal sealed record Scenario(string Provider,int Bytes,string Data,string Append);
